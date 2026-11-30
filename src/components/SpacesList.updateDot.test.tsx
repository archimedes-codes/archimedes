import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import SpacesList from "./SpacesList";
import { resetUpdateStore, runCheck } from "@/lib/updateStore";
import { checkUpdate } from "@/lib/update";

// The Settings door's dot is read from the SHARED updater store, so this file
// drives the real store through its real writer (`runCheck`). Only the Rust seam
// is mocked (`@/lib/update`, wholesale).
vi.mock("@/lib/update", () => ({
  checkUpdate: vi.fn(),
  installUpdate: vi.fn(),
  relaunchApp: vi.fn(),
  listenUpdateProgress: vi.fn(),
}));

// The pane's mount-time reads. Each resolves to the value the pane already
// degrades to, so it renders without a real `invoke` (which rejects in jsdom).
// The settings fixture is reached through a DYNAMIC import inside the factory,
// the route `SpacesList.test.tsx` uses: a top-level import is hoisted past the
// `vi.mock` call and the factory would read it before it exists.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  const { makeSettings } = await import("../test/fixtures/settings");
  return {
    ...actual,
    getSettings: vi.fn().mockResolvedValue(makeSettings()),
    listModels: vi.fn().mockResolvedValue([]),
    listTools: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
    listSessions: vi.fn().mockResolvedValue([]),
    listSpaces: vi.fn().mockResolvedValue([]),
    listAgentDefinitionReports: vi.fn().mockResolvedValue([]),
    saveSettings: vi.fn().mockResolvedValue(undefined),
  };
});

const mockedCheck = vi.mocked(checkUpdate);

/** The Settings door, by its accessible name (`Settings` — the label is the name). */
const settingsDoor = (): HTMLElement => screen.getByRole("button", { name: /Settings/ });

beforeEach(() => {
  resetUpdateStore();
  localStorage.clear();
  mockedCheck.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("SpacesList — the Settings door carries the update dot (ADR 0121)", () => {
  it("renders no update dot while nothing is on offer", async () => {
    render(<SpacesList />);
    await act(async () => {});
    expect(screen.queryByRole("img", { name: "Update available" })).toBeNull();
  });

  it("renders the dot inside the Settings door, labelled for assistive tech", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SpacesList />);
    await act(async () => {
      await runCheck({ silent: true });
    });
    const dot = screen.getByRole("img", { name: "Update available" });
    // The dot is a child of the Settings door, not a sibling: the door's own name
    // stays `Settings`, and the dot is found through the door it belongs to.
    const door = dot.closest("button");
    expect(door).toBeTruthy();
    expect(within(door as HTMLElement).getByText("Settings")).toBeTruthy();
  });

  it("uses the plan's markup: a relative icon wrapper holding the icon and the dot", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SpacesList />);
    await act(async () => {
      await runCheck({ silent: true });
    });
    const dot = screen.getByRole("img", { name: "Update available" });
    const wrapper = dot.parentElement as HTMLElement;
    expect(wrapper.className).toContain("relative");
    expect(wrapper.querySelector("svg")).toBeTruthy();
    expect(dot.className).toContain("absolute");
    expect(dot.className).toContain("bg-destructive");
    expect(dot.className).toContain("rounded-full");
  });

  it("the dot does not rename the Settings door", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SpacesList />);
    await act(async () => {
      await runCheck({ silent: true });
    });
    expect(screen.getByRole("img", { name: "Update available" })).toBeTruthy();
    expect(settingsDoor().textContent).toContain("Settings");
  });

  it("clears the dot when an up-to-date answer replaces the offer", async () => {
    mockedCheck.mockResolvedValueOnce({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(<SpacesList />);
    await act(async () => {
      await runCheck({ silent: false });
    });
    expect(screen.getByRole("img", { name: "Update available" })).toBeTruthy();

    mockedCheck.mockResolvedValueOnce({ state: "upToDate" });
    await act(async () => {
      await runCheck({ silent: false });
    });
    expect(screen.queryByRole("img", { name: "Update available" })).toBeNull();
  });
});
