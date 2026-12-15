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
 * `ALL_MODES` is typed `Record<AppMode, true>` and spells every arm, so
 * BOTH directions fail to compile: add a member and this object is missing a key;
 * drop or rename one and its key here is excess. `appView.test.ts` is the
 * pattern this copies, and its header carries the longer argument.
 *
 * The runtime assertions below are the trivial half, kept because a file with
 * zero `it` blocks is a file vitest reports as failed, not as passed.
 */
const ALL_MODES = {
  spaces: true,
  chat: true,
} satisfies Record<AppMode, true>;

const MODE_NAMES = Object.keys(ALL_MODES).sort();

beforeEach(() => {
  resetStores();
});

describe("the AppMode union", () => {
  it("enumerates the two modes the switcher renders", () => {
    // Spelled out as a sorted list rather than only a length, so a failure names
    // the member that appeared or vanished instead of reporting `2 !== 3`.
    expect(MODE_NAMES).toEqual(["chat", "spaces"]);
  });

  it("has exactly two members", () => {
    // The count is the second half of the pin above: `ALL_MODES` is
    // `satisfies Record<AppMode, true>`, so a widened union is a COMPILE error
    // here, and this assertion is the runtime record of how many members that
    // compile-time object spells.
    expect(MODE_NAMES).toHaveLength(2);
  });
});

describe("useAppMode", () => {
  it("initialises with spaces mode, null pendingSettingsSection, and 0 returnToWorkspaceNonce", () => {
    const state = useAppMode.getState();
    expect(state.mode).toBe("spaces");
    expect(state.pendingSettingsSection).toBeNull();
    expect(state.returnToWorkspaceNonce).toBe(0);
  });

  it("switches mode via setMode", () => {
    useAppMode.getState().setMode("chat");
    expect(useAppMode.getState().mode).toBe("chat");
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
    useAppMode.getState().applyLaunchMode("chat");
    expect(useAppMode.getState().mode).toBe("chat");
    expect(useAppMode.getState().modeChosen).toBe(false);

    // A deliberate navigation: records the choice.
    useAppMode.getState().setMode("spaces");
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().modeChosen).toBe(true);

    // And it STAYS true — a choice made once must not decay back to "unchosen"
    // by simply navigating again.
    useAppMode.getState().setMode("chat");
    expect(useAppMode.getState().modeChosen).toBe(true);
  });

  it("sets and clears pendingSettingsSection", () => {
    useAppMode.getState().requestSettingsSection("modes");
    expect(useAppMode.getState().pendingSettingsSection).toBe("modes");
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
    useAppMode.getState().setMode("chat");
    useAppMode.getState().requestSettingsSection("modes");
    useAppMode.getState().requestReturnToWorkspace();

    resetStores();

    expect(useAppMode.getState()).toEqual(useAppMode.getInitialState());
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });
});

describe("modeForLaunch — which mode a launch opens in", () => {
  it("opens in Chat when Chat is primary and enabled", () => {
    expect(modeForLaunch("chat", true)).toBe("chat");
  });

  it("opens in Spaces when Spaces is primary", () => {
    expect(modeForLaunch("spaces", true)).toBe("spaces");
  });

  it("opens in Spaces when Chat is DISABLED even though Chat is primary", () => {
    // The reachable bad state: pick Chat as primary, then turn Chat off. Opening
    // in Chat would land the person in a mode with NO segment in the switcher,
    // i.e. no way back to Spaces from the rail. The toggle outranks the order.
    expect(modeForLaunch("chat", false)).toBe("spaces");
  });

  it("opens in Spaces while settings are still loading (both undefined)", () => {
    // `settings === null` before `get_settings` resolves. Spaces is what every
    // launch did before this setting existed, so the loading state must not
    // flash a different mode.
    expect(modeForLaunch(undefined, undefined)).toBe("spaces");
    expect(modeForLaunch("chat", undefined)).toBe("chat");
  });

  it("falls an unknown `primaryMode` back to Spaces — INCLUDING a stored \"mail\"", () => {
    // THE FALLBACK IS DELIBERATE AND IS PINNED ON PURPOSE. A hand-edited
    // `settings.json` is a real producer and there is no clamping layer, so a
    // person whose file still says `"primaryMode": "mail"` reads that value into
    // a type that no longer has the member — a type LIE on read. Without this
    // fallback the launch would try to enter a mode with no segment, i.e. exactly
    // the person this change must not strand. Anything OUTSIDE the known values
    // is Spaces, judged here at the use site.
    expect(modeForLaunch("mail" as never, true)).toBe("spaces");
    expect(modeForLaunch("anything-else" as never, true)).toBe("spaces");
  });
});

describe("modeAfterSettingsChange — leaving a mode when its feature is switched off", () => {
  it("holds the mode when Chat is still enabled", () => {
    expect(modeAfterSettingsChange("chat", "chat", true)).toBe("chat");
    expect(modeAfterSettingsChange("spaces", "chat", true)).toBe("spaces");
  });

  it("moves out of Chat when Chat becomes disabled", () => {
    // The store would otherwise keep reading "chat" while the segment is gone,
    // so closing Settings would render the Chat pane with no way to leave it.
    expect(modeAfterSettingsChange("chat", "spaces", false)).toBe("spaces");
    expect(modeAfterSettingsChange("chat", "chat", false)).toBe("spaces");
  });

  it("is a no-op in Spaces, so it cannot disturb an unrelated settings save", () => {
    expect(modeAfterSettingsChange("spaces", "spaces", false)).toBe("spaces");
    expect(
      modeAfterSettingsChange("spaces", "chat", undefined),
    ).toBe("spaces");
  });

  it("uses explicit modeOrder when provided, picking the first enabled mode", () => {
    expect(effectiveModeOrder(["chat", "spaces"], "spaces")).toEqual([
      "chat",
      "spaces",
    ]);
    expect(effectiveModeOrder(["spaces", "chat"], "spaces")).toEqual([
      "spaces",
      "chat",
    ]);
    expect(effectiveModeOrder(["chat", "chat"], "spaces")).toEqual([
      "chat",
      "spaces",
    ]);
    expect(effectiveModeOrder(null, "spaces")).toEqual(["spaces", "chat"]);
    expect(effectiveModeOrder(null, "chat")).toEqual(["chat", "spaces"]);

    expect(modeForLaunch("chat", false, ["chat", "spaces"])).toBe("spaces");
    expect(modeAfterSettingsChange("chat", "chat", false, ["chat", "spaces"])).toBe(
      "spaces",
    );
  });

  it("DROPS a `modeOrder` entry outside the union instead of passing it through", () => {
    // THE REASON THIS IS A TEST AND NOT OBVIOUS: `ModeSwitcher` looks each entry
    // up in an exhaustive `Record<AppMode, Segment>`. An unknown entry surviving
    // the filter would produce `undefined` in the segment array — a React key
    // crash, not a missing button. A stored `"mail"` in `settings.json` is
    // exactly that entry, and it is dropped here.
    expect(effectiveModeOrder(["mail", "chat", "spaces"], "spaces")).toEqual([
      "chat",
      "spaces",
    ]);
    expect(effectiveModeOrder(["mail"], "spaces")).toEqual(["spaces", "chat"]);
    // And the launch rule agrees: no segment, no launch into it.
    expect(modeForLaunch("mail" as never, true, ["mail", "spaces"])).toBe(
      "spaces",
    );
  });
});