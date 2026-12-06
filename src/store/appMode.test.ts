import { beforeEach, describe, expect, it } from "vitest";
import {
  effectiveModeOrder,
  modeAfterSettingsChange,
  modeForLaunch,
  useAppMode,
  type AppMode,
} from "./appMode";
import { resetStores } from "../test/resetStores";

/**
 * The MEMBER PIN for the `AppMode` union — the compile-time ratchet
 * `src/lib/appView.test.ts:32-56` holds over `AppView` and `AppMode` did NOT
 * have.
 *
 * WHY THIS EXISTS. `AppMode` had NO member pin anywhere in the tree (no
 * `satisfies Record<AppMode, true>`, unlike `AppView`'s), so widening it from
 * two members to three was caught only where a widened type happens to be
 * REQUIRED — and nowhere else. The one that matters is
 * `ModeSwitcher`'s column count, which was a BINARY ternary
 * (`segments.length === 2 ? "grid-cols-2" : "grid-cols-3"`): a fourth member
 * would have rendered four buttons in a three-column grid, a wrapped row with an
 * empty cell, with a green `tsc` and a plausible DOM. That is a green-build
 * blind spot, and a member pin is the cheap fix for it.
 *
 * `ALL_MODES` is typed `Record<AppMode, true>` and spells all three arms, so
 * BOTH directions fail to compile: add a member and this object is missing a key;
 * drop or rename one and its key here is excess. `appView.test.ts` is the
 * pattern this copies, and its header carries the longer argument.
 *
 * The runtime assertions below are the trivial half, kept because a file with
 * zero `it` blocks is a file vitest reports as failed, not as passed.
 */
const ALL_MODES = {
  spaces: true,
  mail: true,
  chat: true,
} satisfies Record<AppMode, true>;

const MODE_NAMES = Object.keys(ALL_MODES).sort();

beforeEach(() => {
  resetStores();
});

describe("the AppMode union", () => {
  it("enumerates the three modes the switcher renders", () => {
    // Spelled out as a sorted list rather than only a length, so a failure names
    // the member that appeared or vanished instead of reporting `3 !== 4`.
    expect(MODE_NAMES).toEqual(["chat", "mail", "spaces"]);
  });

  it("has exactly three members", () => {
    // The count is the second half of the pin above: `ALL_MODES` is
    // `satisfies Record<AppMode, true>`, so a widened union is a COMPILE error
    // here, and this assertion is the runtime record of how many members that
    // compile-time object spells.
    expect(MODE_NAMES).toHaveLength(3);
  });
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
    expect(modeForLaunch("mail", true, true)).toBe("mail");
  });

  it("opens in Chat when Chat is primary and enabled", () => {
    // The third mode is a first-class launch target, not a special case bolted
    // onto the Mail rule.
    expect(modeForLaunch("chat", true, true)).toBe("chat");
  });

  it("opens in Spaces when Spaces is primary, and Mail is enabled", () => {
    expect(modeForLaunch("spaces", true, true)).toBe("spaces");
  });

  it("opens in Spaces when Mail is DISABLED even though Mail is primary", () => {
    // The reachable bad state: pick Mail as primary, then turn Mail off. Opening
    // in Mail would land the person in a mode with NO segment in the switcher,
    // i.e. no way back to Spaces from the rail. The toggle outranks the order.
    expect(modeForLaunch("mail", false, true)).toBe("spaces");
  });

  it("opens in Spaces when Chat is DISABLED even though Chat is primary", () => {
    // The GENERALISED half of the same rule, pinned for the second mode: a
    // disabled mode wins over a `primaryMode` naming it, for both of them.
    expect(modeForLaunch("chat", true, false)).toBe("spaces");
  });

  it("opens in Spaces while settings are still loading (both undefined)", () => {
    // `settings === null` before `get_settings` resolves. Spaces is what every
    // launch did before this setting existed, so the loading state must not
    // flash a different mode.
    expect(modeForLaunch(undefined, undefined, undefined)).toBe("spaces");
    expect(modeForLaunch("mail", undefined, undefined)).toBe("mail");
    expect(modeForLaunch("chat", undefined, undefined)).toBe("chat");
    // An unknown `primaryMode` from a hand-edited settings.json is read VERBATIM
    // by the backend (no clamping layer), so the use site treats anything
    // OUTSIDE the three known values as Spaces rather than trusting the type.
    expect(modeForLaunch("anything-else" as never, true, true)).toBe("spaces");
  });
});

describe("modeAfterSettingsChange — leaving a mode when its feature is switched off", () => {
  it("holds the mode when Mail is still enabled", () => {
    expect(modeAfterSettingsChange("mail", "mail", true, true)).toBe("mail");
    expect(modeAfterSettingsChange("spaces", "mail", true, true)).toBe("spaces");
  });

  it("holds the mode when Chat is still enabled", () => {
    expect(modeAfterSettingsChange("chat", "chat", true, true)).toBe("chat");
    expect(modeAfterSettingsChange("spaces", "chat", true, true)).toBe("spaces");
  });

  it("moves out of Mail when Mail becomes disabled", () => {
    // The store would otherwise keep reading "mail" while the segment is gone,
    // so closing Settings would render the Mail pane with no way to leave it.
    expect(modeAfterSettingsChange("mail", "spaces", false, true)).toBe("spaces");
    expect(modeAfterSettingsChange("mail", "mail", false, true)).toBe("spaces");
  });

  it("moves out of Chat when Chat becomes disabled — the rule is not Mail-specific", () => {
    // The pre-existing rule read `current !== "mail"`, so a widened union would
    // have left a person sitting in Chat with no Chat segment to click. Same
    // trap, second mode.
    expect(modeAfterSettingsChange("chat", "spaces", true, false)).toBe("spaces");
    expect(modeAfterSettingsChange("chat", "chat", true, false)).toBe("spaces");
  });

  it("leaves an unaffected mode alone when the OTHER mode is switched off", () => {
    expect(modeAfterSettingsChange("chat", "spaces", false, true)).toBe("chat");
    expect(modeAfterSettingsChange("mail", "spaces", true, false)).toBe("mail");
  });

  it("is a no-op in Spaces, so it cannot disturb an unrelated settings save", () => {
    expect(modeAfterSettingsChange("spaces", "spaces", false, false)).toBe("spaces");
    expect(modeAfterSettingsChange("spaces", "mail", undefined, undefined)).toBe("spaces");
  });

  it("uses explicit modeOrder when provided, picking the first enabled mode", () => {
    expect(effectiveModeOrder(["chat", "mail", "spaces"], "spaces")).toEqual([
      "chat",
      "mail",
      "spaces",
    ]);
    expect(effectiveModeOrder(["spaces", "mail", "chat"], "spaces")).toEqual([
      "spaces",
      "mail",
      "chat",
    ]);
    expect(effectiveModeOrder(["chat", "chat"], "spaces")).toEqual([
      "chat",
      "spaces",
      "mail",
    ]);
    expect(effectiveModeOrder(null, "spaces")).toEqual([
      "spaces",
      "chat",
      "mail",
    ]);
    expect(effectiveModeOrder(null, "mail")).toEqual(["mail", "spaces", "chat"]);

    expect(
      modeForLaunch("mail", false, true, ["mail", "chat", "spaces"]),
    ).toBe("chat");
    expect(
      modeAfterSettingsChange("mail", "mail", false, true, [
        "mail",
        "chat",
        "spaces",
      ]),
    ).toBe("chat");
  });
});

