import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import ModeSwitcher from "./ModeSwitcher";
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

const mockedCheck = vi.mocked(checkUpdate);

const renderSwitcher = () =>
  render(
    <ModeSwitcher
      mode="spaces"
      currentView="workspace"
      primaryMode="spaces"
      mailEnabled
      chatEnabled
      onSelectSpaces={vi.fn()}
      onSelectMail={vi.fn()}
      onSelectChat={vi.fn()}
      onToggleSettings={vi.fn()}
    />,
  );

/** The Settings door, by its accessible name (`aria-label="Settings"`). */
const settingsDoor = (): HTMLElement =>
  screen.getByRole("button", { name: "Settings" });

beforeEach(() => {
  resetUpdateStore();
  localStorage.clear();
  mockedCheck.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("ModeSwitcher — the Settings door carries the update dot (ADR 0121)", () => {
  it("renders no update dot while nothing is on offer", async () => {
    renderSwitcher();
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
    renderSwitcher();
    await act(async () => {
      await runCheck({ silent: true });
    });
    const dot = screen.getByRole("img", { name: "Update available" });
    // The dot is a child of the Settings door, not a sibling: the door's own name
    // stays `Settings`, and the dot is found through the door it belongs to.
    const door = dot.closest("button");
    expect(door).toBeTruthy();
    expect(door?.getAttribute("aria-label")).toBe("Settings");
  });

  it("uses the plan's markup: a relative icon wrapper holding the icon and the dot", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    renderSwitcher();
    await act(async () => {
      await runCheck({ silent: true });
    });
    const dot = screen.getByRole("img", { name: "Update available" });
    const wrapper = dot.parentElement as HTMLElement;
    expect(wrapper.className).toContain("relative");
    expect(wrapper.querySelector("svg")).toBeTruthy();
    expect(dot.className).toContain("absolute");
    // The dot's own `--color-attention` role, not `--color-warning`: a pending
    // update is an attention state, and orange is the hue the rest of the app
    // already spends on caution/error. See `trafficLight.ts`.
    expect(dot.className).toContain("bg-attention");
    expect(dot.className).toContain("rounded-full");
  });

  it("the dot does not rename the Settings door", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    renderSwitcher();
    await act(async () => {
      await runCheck({ silent: true });
    });
    expect(screen.getByRole("img", { name: "Update available" })).toBeTruthy();
    expect(settingsDoor().getAttribute("aria-label")).toBe("Settings");
  });

  it("clears the dot when an up-to-date answer replaces the offer", async () => {
    mockedCheck.mockResolvedValueOnce({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    renderSwitcher();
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
