import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import ModeSwitcher from "./ModeSwitcher";
import { resetUpdateStore, runCheck } from "@/lib/updateStore";
import { checkUpdate } from "@/lib/update";

vi.mock("@/lib/update", () => ({
  checkUpdate: vi.fn(),
  installUpdate: vi.fn(),
  relaunchApp: vi.fn(),
  listenUpdateProgress: vi.fn(),
}));

const mockedCheck = vi.mocked(checkUpdate);

/** The two new props are REQUIRED rather than defaulted on purpose: a default
 *  here would be a second copy of the backend's `default_true` /
 *  `default_primary_mode`, and the settings object is the only source that
 *  should decide. `App` supplies the backend defaults while settings are still
 *  loading, so a test spelling them out is describing a real document. */
const PROPS = {
  primaryMode: "spaces",
  mailEnabled: true,
  onSelectSpaces: () => {},
  onSelectMail: () => {},
  onToggleSettings: () => {},
} as const;

/** The rendered segments in DOM order — the assertion that "primary is first"
 *  is about ORDER, which `getByRole` alone cannot express. */
const order = () =>
  Array.from(
    screen.getByTestId("mode-switcher").querySelectorAll("button"),
  ).map((b) => b.getAttribute("aria-label"));

beforeEach(() => {
  resetUpdateStore();
  localStorage.clear();
  mockedCheck.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("ModeSwitcher", () => {
  it("renders Spaces, Mail, and Settings segments with correct aria-pressed in spaces mode", () => {
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    const switcher = screen.getByTestId("mode-switcher");
    expect(switcher).toBeTruthy();

    const spaces = screen.getByRole("button", { name: "Spaces" });
    const mail = screen.getByRole("button", { name: "Mail" });
    const settings = screen.getByRole("button", { name: "Settings" });

    expect(spaces.getAttribute("aria-pressed")).toBe("true");
    expect(mail.getAttribute("aria-pressed")).toBe("false");
    expect(settings.getAttribute("aria-pressed")).toBe("false");
    expect(spaces.className).toContain("bg-selected");
    expect(mail.className).not.toContain("bg-selected");
    expect(settings.className).not.toContain("bg-selected");
  });

  it("marks Mail pressed in mail mode and Settings pressed when currentView is settings", () => {
    const { rerender } = render(
      <ModeSwitcher
        mode="mail"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: "Spaces" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("false");

    rerender(
      <ModeSwitcher
        mode="mail"
        currentView="settings"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: "Spaces" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Settings" }).className).toContain("bg-selected");
  });

  it("invokes onSelectSpaces, onSelectMail, and onToggleSettings on click", () => {
    const onSelectSpaces = vi.fn();
    const onSelectMail = vi.fn();
    const onToggleSettings = vi.fn();
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={onSelectSpaces}
        onSelectMail={onSelectMail}
        onToggleSettings={onToggleSettings}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    expect(onSelectMail).toHaveBeenCalledTimes(1);
    expect(onToggleSettings).toHaveBeenCalledTimes(1);
  });

  it("shows a brand unread dot on Mail only when unreadMailCount > 0", () => {
    const { rerender } = render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        unreadMailCount={0}
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    expect(screen.queryByTestId("mail-unread-dot")).toBeNull();

    rerender(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        unreadMailCount={3}
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    const dot = screen.getByTestId("mail-unread-dot");
    expect(dot.className).toContain("bg-brand");
    expect(dot.closest("button")).toBe(screen.getByRole("button", { name: "Mail" }));
  });

  it("renders the caution update dot on Settings when an update is pending", async () => {
    mockedCheck.mockResolvedValue({
      state: "available",
      version: "0.2.0",
      notes: null,
      date: null,
    });
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );
    expect(screen.queryByRole("img", { name: "Update available" })).toBeNull();

    await act(async () => {
      await runCheck({ silent: true });
    });

    const dot = screen.getByRole("img", { name: "Update available" });
    expect(dot.className).toContain("bg-caution");
    expect(dot.closest("button")).toBe(screen.getByRole("button", { name: "Settings" }));
  });

  describe("primary mode ordering and the Mail toggle", () => {
    it("renders Spaces, Mail, Settings when Spaces is primary", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled
        />,
      );
      expect(order()).toEqual(["Spaces", "Mail", "Settings"]);
    });

    it("renders Mail, Spaces, Settings when Mail is primary — Settings stays THIRD", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled
        />,
      );
      // The order is a DOM-order fact, not a CSS one: keyboard focus and a
      // screen reader follow this, so a `order:` utility would pass a
      // visual-only test and fail this one.
      expect(order()).toEqual(["Mail", "Spaces", "Settings"]);
    });

    it("drops the Mail segment entirely when Mail is disabled, leaving two columns", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Settings"]);
      // The grid follows the segments RENDERED, so no empty third cell is left
      // where the button used to be.
      const grid = screen
        .getByTestId("mode-switcher")
        .querySelector(".grid-cols-2");
      expect(grid).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).toBeNull();
    });

    it("drops Mail even when Mail is the PRIMARY mode — the toggle wins over the order", () => {
      // The reachable combination: pick Mail as primary, then turn Mail off.
      // `primaryMode` says nothing when there is only one workspace mode left,
      // and the rail must never offer a mode the person has disabled.
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Settings"]);
    });

    it("keeps three columns and Spaces first when Mail is enabled but Spaces is primary", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled
        />,
      );
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).not.toBeNull();
    });

    it("routes the click on each segment to its own callback regardless of order", () => {
      // The regression this guards: with the segments reordered, a positional
      // handler (index-based rather than per-segment) would fire the WRONG
      // callback for a Mail-primary user.
      const onSelectSpaces = vi.fn();
      const onSelectMail = vi.fn();
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled
          onSelectSpaces={onSelectSpaces}
          onSelectMail={onSelectMail}
          onToggleSettings={vi.fn()}
        />,
      );
      fireEvent.click(screen.getByRole("button", { name: "Mail" }));
      fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
      expect(onSelectMail).toHaveBeenCalledTimes(1);
      expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    });
  });
});
