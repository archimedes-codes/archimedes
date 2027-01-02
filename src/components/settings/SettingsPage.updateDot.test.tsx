import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import SettingsPage from "./SettingsPage";
import { SIDEBAR_GROUPS_DATA } from "./SettingsSidebar";
import { resetUpdateStore, runCheck } from "@/lib/updateStore";
import { checkUpdate } from "@/lib/update";
import { useAppMode } from "@/store/appMode";

// The Updates entry's dot is read from the SHARED updater store
// (`useSyncExternalStore(subscribe, getUpdatePending)`), so this file drives the
// store's real state through its real writer (`runCheck`) rather than stubbing
// the store. Only the Rust seam is mocked (`@/lib/update`, wholesale, the
// `UpdateSection.test.tsx` shape).
vi.mock("@/lib/update", () => ({
  checkUpdate: vi.fn(),
  installUpdate: vi.fn(),
  relaunchApp: vi.fn(),
  listenUpdateProgress: vi.fn(),
}));

vi.mock("@/lib/version", () => ({
  getAppInfo: vi.fn().mockResolvedValue({ version: "0.1.0", platform: "linux" }),
}));

// The page's mount-time reads. Each one resolves to the empty value the page
// already degrades to, so the page renders its nav without a real `invoke`
// (which rejects in jsdom and would log a failure no test reads). The shapes
// are the minimum the page reads on mount, not a full document.
vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    getSettings: vi.fn().mockResolvedValue(null),
    listModels: vi.fn().mockResolvedValue([]),
    listProviderStatuses: vi.fn().mockResolvedValue({}),
    listTools: vi.fn().mockResolvedValue([]),
    listKnownProviders: vi.fn().mockResolvedValue([]),
    listSessions: vi.fn().mockResolvedValue([]),
    shellSandboxAvailable: vi.fn().mockResolvedValue(false),
    getProviderBudget: vi.fn().mockResolvedValue([]),
  };
});

const mockedCheck = vi.mocked(checkUpdate);

/** The Updates nav entry, by its accessible name (the label is the name). */
const updatesButton = (): HTMLElement =>
  screen.getByRole("button", { name: "Updates & about" });

/** The update dot, found through the entry it sits on. */
const dotIn = (button: HTMLElement): Element | null =>
  button.querySelector('[data-slot="indicator"]');

beforeEach(() => {
  resetUpdateStore();
  useAppMode.setState(useAppMode.getInitialState(), true);
  localStorage.clear();
  mockedCheck.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("SettingsPage — the Updates entry carries the update dot (ADR 0121)", () => {
  it("shows no dot while nothing is on offer", async () => {
    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {});
    expect(dotIn(updatesButton())).toBeNull();
  });

  it("shows the dot once the background check finds an update", async () => {
    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {});
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    await act(async () => {
      await runCheck({ silent: true });
    });
    expect(dotIn(updatesButton())).not.toBeNull();
  });

  it("keeps the dot after an install has downloaded, until the user restarts", async () => {
    // A downloaded update is still an update the user has not acted on, so the
    // dot must not clear when the install settles (ADR 0121: `available` OR
    // `downloaded`).
    const { installUpdate } = await import("@/lib/update");
    vi.mocked(installUpdate).mockResolvedValue(undefined);
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {
      await runCheck({ silent: false });
    });
    const { runInstall } = await import("@/lib/updateStore");
    await act(async () => {
      await runInstall("0.2.0", null, null);
    });
    expect(dotIn(updatesButton())).not.toBeNull();
  });

  it("clears the dot when an up-to-date answer replaces the offer", async () => {
    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {});
    mockedCheck.mockResolvedValueOnce({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    await act(async () => {
      await runCheck({ silent: false });
    });
    expect(dotIn(updatesButton())).not.toBeNull();

    mockedCheck.mockResolvedValueOnce({ state: "upToDate" });
    await act(async () => {
      await runCheck({ silent: false });
    });
    expect(dotIn(updatesButton())).toBeNull();
  });

  it("the dot does not change the entry's accessible name", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {
      await runCheck({ silent: true });
    });
    expect(updatesButton().getAttribute("aria-label")).toBe("Updates & about");
    expect(dotIn(updatesButton())).not.toBeNull();
  });
});

describe("SettingsPage — pendingSettingsSection navigation", () => {
  // THE SURVEYOR'S OWN NOTE: this whole `describe` used to be about the EMAIL
  // section. Its subject section is gone with the email surface, and the case is
  // re-pointed at `Modes` — a section that still exists and is still reachable
  // through the same `useAppMode` request — so the mechanism keeps a live pin and
  // no case is silently dropped. NOTHING ELSE calls `requestSettingsSection` any
  // more (measured: `git grep -n requestSettingsSection -- src` outside
  // `store/appMode*` reports this one site), so this is the mechanism's only
  // coverage left and it is worth keeping.
  //
  // The `SIDEBAR_GROUPS_DATA` pin beside it is the other half: that `Modes` is a
  // row the rail renders at all, read off the list rather than through the DOM.
  it("selects the Modes section when requested via useAppMode and clears pendingSettingsSection", async () => {
    useAppMode.getState().requestSettingsSection("modes");

    render(<SettingsPage onReturnToWorkspace={() => {}} />);
    await act(async () => {});

    // `Modes` is a row of the rail — asserted off the DATA so the claim does not
    // depend on a `nav button` walk that would still pass if the row rendered in
    // the wrong group.
    expect(
      SIDEBAR_GROUPS_DATA.flatMap((group) => group.items.map((item) => item.id)),
    ).toContain("modes");

    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
    // THE SECTION BODY IS NOT ASSERTED HERE, and that is a fact about this file's
    // fixture rather than about the mechanism: `getSettings` resolves `null`, so
    // every section that takes a `settings` prop renders `null` and the content
    // column stays empty. The case's subject is the STORE half of the handoff —
    // `requestSettingsSection` -> `selectSection` -> `clearPendingSettingsSection`
    // — and `pendingSettingsSection` reaching `null` is the whole of it. `App`'s
    // effect (`setView("settings")`) is a second half this file cannot see, because
    // it renders the page and not `App`.
    expect(screen.queryByRole("button", { name: "Check for updates" })).toBeNull();
  });
});
