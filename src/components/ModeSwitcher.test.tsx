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

/** `chatEnabled` / `onSelectChat` are REQUIRED rather than defaulted on purpose:
 *  a default here would be a second copy of the backend's `default_true` /
 *  `default_primary_mode`, and the settings object is the only source that should
 *  decide. `App` supplies the backend defaults while settings are still loading,
 *  so a test spelling them out is describing a real document.
 *
 *  The third Client Mode is a first-class segment, not a special case the
 *  component guesses at. */
const PROPS = {
  primaryMode: "spaces",
  chatEnabled: true,
  onSelectSpaces: () => {},
  onSelectChat: () => {},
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
  it("renders Spaces, Chat, and Settings segments with correct aria-pressed in spaces mode", () => {
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectChat={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    const switcher = screen.getByTestId("mode-switcher");
    expect(switcher).toBeTruthy();

    const spaces = screen.getByRole("button", { name: "Spaces" });
    const chat = screen.getByRole("button", { name: "Chat" });
    const settings = screen.getByRole("button", { name: "Settings" });

    expect(spaces.getAttribute("aria-pressed")).toBe("true");
    expect(chat.getAttribute("aria-pressed")).toBe("false");
    expect(settings.getAttribute("aria-pressed")).toBe("false");
    expect(spaces.className).toContain("bg-m3-secondary-container");
    expect(chat.className).not.toContain("bg-m3-secondary-container");
    expect(settings.className).not.toContain("bg-m3-secondary-container");
  });

  it("marks Chat pressed in chat mode and Settings pressed when currentView is settings", () => {
    const { rerender } = render(
      <ModeSwitcher
        mode="chat"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectChat={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: "Spaces" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Chat" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("false");

    rerender(
      <ModeSwitcher
        mode="chat"
        currentView="settings"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectChat={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: "Spaces" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Chat" }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Settings" }).className).toContain("bg-m3-secondary-container");
  });

  it("invokes onSelectSpaces, onSelectChat, and onToggleSettings on click", () => {
    const onSelectSpaces = vi.fn();
    const onSelectChat = vi.fn();
    const onToggleSettings = vi.fn();
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={onSelectSpaces}
        onSelectChat={onSelectChat}
        onToggleSettings={onToggleSettings}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    expect(onSelectChat).toHaveBeenCalledTimes(1);
    expect(onToggleSettings).toHaveBeenCalledTimes(1);
  });

  it("renders the attention dot on Settings when an update is pending", async () => {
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
        onSelectChat={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );
    expect(screen.queryByRole("img", { name: "Update available" })).toBeNull();

    await act(async () => {
      await runCheck({ silent: true });
    });

    const dot = screen.getByRole("img", { name: "Update available" });
    expect(dot.getAttribute("data-indicator")).toBe("attention");
    expect(dot.className).toContain("bg-attention");
    expect(dot.closest("button")).toBe(screen.getByRole("button", { name: "Settings" }));
  });

  describe("primary mode ordering, the feature toggle, and the grid", () => {
    it("renders Spaces, Chat, Settings when Spaces is primary", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          chatEnabled
        />,
      );
      expect(order()).toEqual(["Spaces", "Chat", "Settings"]);
    });

    it("renders Chat, Spaces when Chat is primary — Settings stays LAST", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          chatEnabled
        />,
      );
      // The order is a DOM-order fact, not a CSS one: keyboard focus and a
      // screen reader follow this, so a `order:` utility would pass a
      // visual-only test and fail this one.
      expect(order()).toEqual(["Chat", "Spaces", "Settings"]);
    });

    it("drops the Chat segment entirely when Chat is disabled, leaving two columns", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          chatEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Settings"]);
      // The grid follows the segments RENDERED, so no empty cell is left where
      // the button used to be.
      const grid = screen
        .getByTestId("mode-switcher")
        .querySelector(".grid-cols-2");
      expect(grid).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).toBeNull();
    });

    it("drops Chat even when Chat is the PRIMARY mode — the toggle wins over the order", () => {
      // The reachable combination: pick Chat as primary, then turn Chat off.
      // `primaryMode` says nothing about a mode that is not rendered, and the
      // rail must never offer a mode the person has disabled.
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          chatEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Settings"]);
    });

    it("renders three segments in a THREE-column grid and no grid-cols-4 anywhere", () => {
      // THE ANTI-4-IN-3 PIN, kept after the mail segment left. The column count
      // used to be the binary
      // `segments.length === 2 ? "grid-cols-2" : "grid-cols-3"`, so a fourth
      // segment silently produced four buttons in three columns: a wrapped row
      // with an empty cell, a correct DOM and a green build. The rail is now
      // `[spaces, chat, settings]`, so three-in-three is the shape to pin and
      // four-in-three is the shape the expression exists to make impossible.
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          chatEnabled
        />,
      );
      expect(
        screen.getByTestId("mode-switcher").querySelectorAll("button"),
      ).toHaveLength(3);
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-4"),
      ).toBeNull();
    });

    it("routes the click on each segment to its own callback regardless of order", () => {
      // The regression this guards: with the segments reordered, a positional
      // handler (index-based rather than per-segment) would fire the WRONG
      // callback for a Chat-primary user.
      const onSelectSpaces = vi.fn();
      const onSelectChat = vi.fn();
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          chatEnabled
          onSelectSpaces={onSelectSpaces}
          onSelectChat={onSelectChat}
          onToggleSettings={vi.fn()}
        />,
      );
      fireEvent.click(screen.getByRole("button", { name: "Chat" }));
      fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
      expect(onSelectChat).toHaveBeenCalledTimes(1);
      expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    });
  });

  describe("aria-pressed across the workspace modes", () => {
    const pressed = () =>
      Array.from(
        screen.getByTestId("mode-switcher").querySelectorAll("button"),
      ).map(
        (b) => `${b.getAttribute("aria-label")}=${b.getAttribute("aria-pressed")}`,
      );

    it("presses Chat and only Chat in chat mode", () => {
      render(
        <ModeSwitcher
          mode="chat"
          currentView="workspace"
          {...PROPS}
          onSelectChat={vi.fn()}
        />,
      );
      expect(pressed()).toEqual([
        "Spaces=false",
        "Chat=true",
        "Settings=false",
      ]);
      expect(
        screen.getByRole("button", { name: "Chat" }).className,
      ).toContain("bg-m3-secondary-container");
    });

    it("presses Settings, and no workspace mode, while the settings view is up", () => {
      render(
        <ModeSwitcher
          mode="chat"
          currentView="settings"
          {...PROPS}
          onSelectChat={vi.fn()}
        />,
      );
      expect(pressed()).toEqual([
        "Spaces=false",
        "Chat=false",
        "Settings=true",
      ]);
    });

    it("honours an explicit modeOrder (e.g. Chat, Spaces) with Settings still last", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          modeOrder={["chat", "spaces"]}
          onSelectChat={vi.fn()}
        />,
      );
      expect(
        screen.getAllByRole("button").map((b) => b.getAttribute("aria-label")),
      ).toEqual(["Chat", "Spaces", "Settings"]);
    });

    it("renders traffic-light dots (green working, blue notification) on the modes you are NOT in, with no spinners", () => {
      const { rerender } = render(
        <ModeSwitcher
          mode="spaces"
          currentView="settings"
          {...PROPS}
          spacesIndicator={null}
          chatIndicator={null}
        />,
      );

      expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
      expect(screen.queryByTestId("chat-mode-dot")).toBeNull();

      // Settings view: no workspace mode is the one you are in, so all show.
      rerender(
        <ModeSwitcher
          mode="spaces"
          currentView="settings"
          {...PROPS}
          spacesIndicator="working"
          chatIndicator="attention"
        />,
      );

      const spacesDot = screen.getByTestId("spaces-mode-dot");
      const chatDot = screen.getByTestId("chat-mode-dot");

      expect(spacesDot.getAttribute("data-indicator")).toBe("working");
      expect(spacesDot.className).toContain("bg-success");
      expect(spacesDot.className).toContain("rounded-full");
      expect(spacesDot.className).toContain("absolute");
      expect(spacesDot.closest("button")).toBe(
        screen.getByRole("button", { name: "Spaces" }),
      );

      expect(chatDot.getAttribute("data-indicator")).toBe("attention");
      expect(chatDot.className).toContain("bg-attention");
      expect(chatDot.closest("button")).toBe(
        screen.getByRole("button", { name: "Chat" }),
      );

      // No spinners remain anywhere inside the switcher.
      expect(screen.queryByTestId("spaces-working-spinner")).toBeNull();
      expect(screen.queryByTestId("chat-working-spinner")).toBeNull();
      expect(screen.queryByRole("status")).toBeNull();
    });

    it("never shows a dot on the mode you are currently in", () => {
      render(
        <ModeSwitcher
          mode="chat"
          currentView="workspace"
          {...PROPS}
          spacesIndicator="working"
          chatIndicator="attention"
        />,
      );
      expect(screen.queryByTestId("chat-mode-dot")).toBeNull();
      expect(screen.getByTestId("spaces-mode-dot")).toBeTruthy();
    });
  });
});