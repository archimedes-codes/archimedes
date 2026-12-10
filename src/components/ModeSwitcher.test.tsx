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
 *  loading, so a test spelling them out is describing a real document.
 *
 *  `chatEnabled` / `onSelectChat` join for the same reason — the third Client
 *  Mode is a first-class segment, not a special case the component guesses at. */
const PROPS = {
  primaryMode: "spaces",
  mailEnabled: true,
  chatEnabled: true,
  onSelectSpaces: () => {},
  onSelectMail: () => {},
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
  it("renders Spaces, Mail, Chat, and Settings segments with correct aria-pressed in spaces mode", () => {
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={vi.fn()}
        onSelectMail={vi.fn()}
        onSelectChat={vi.fn()}
        onToggleSettings={vi.fn()}
      />,
    );

    const switcher = screen.getByTestId("mode-switcher");
    expect(switcher).toBeTruthy();

    const spaces = screen.getByRole("button", { name: "Spaces" });
    const mail = screen.getByRole("button", { name: "Mail" });
    const chat = screen.getByRole("button", { name: "Chat" });
    const settings = screen.getByRole("button", { name: "Settings" });

    expect(spaces.getAttribute("aria-pressed")).toBe("true");
    expect(mail.getAttribute("aria-pressed")).toBe("false");
    expect(chat.getAttribute("aria-pressed")).toBe("false");
    expect(settings.getAttribute("aria-pressed")).toBe("false");
    expect(spaces.className).toContain("bg-selected");
    expect(mail.className).not.toContain("bg-selected");
    expect(chat.className).not.toContain("bg-selected");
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

  it("invokes onSelectSpaces, onSelectMail, onSelectChat, and onToggleSettings on click", () => {
    const onSelectSpaces = vi.fn();
    const onSelectMail = vi.fn();
    const onSelectChat = vi.fn();
    const onToggleSettings = vi.fn();
    render(
      <ModeSwitcher
        mode="spaces"
        currentView="workspace"
        {...PROPS}
        onSelectSpaces={onSelectSpaces}
        onSelectMail={onSelectMail}
        onSelectChat={onSelectChat}
        onToggleSettings={onToggleSettings}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    expect(onSelectMail).toHaveBeenCalledTimes(1);
    expect(onSelectChat).toHaveBeenCalledTimes(1);
    expect(onToggleSettings).toHaveBeenCalledTimes(1);
  });

  it("shows a blue notification dot on Mail only when unreadMailCount > 0", () => {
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

    expect(screen.queryByTestId("mail-mode-dot")).toBeNull();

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

    const dot = screen.getByTestId("mail-mode-dot");
    expect(dot.getAttribute("data-indicator")).toBe("notification");
    expect(dot.className).toContain("bg-icon-blue");
    expect(dot.closest("button")).toBe(screen.getByRole("button", { name: "Mail" }));
  });

  it("renders the orange action dot on Settings when an update is pending", async () => {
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
    expect(dot.getAttribute("data-indicator")).toBe("action");
    expect(dot.className).toContain("bg-warning");
    expect(dot.closest("button")).toBe(screen.getByRole("button", { name: "Settings" }));
  });

  describe("primary mode ordering, the two feature toggles, and the grid", () => {
    it("renders Spaces, Chat, Mail, Settings when Spaces is primary", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled
          chatEnabled
        />,
      );
      expect(order()).toEqual(["Spaces", "Chat", "Mail", "Settings"]);
    });

    it("renders Mail, Spaces, Chat when Mail is primary — Settings stays LAST", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled
          chatEnabled
        />,
      );
      // The order is a DOM-order fact, not a CSS one: keyboard focus and a
      // screen reader follow this, so a `order:` utility would pass a
      // visual-only test and fail this one.
      expect(order()).toEqual(["Mail", "Spaces", "Chat", "Settings"]);
    });

    it("renders Chat, Spaces, Mail when Chat is primary — the fixed tail order is Spaces, Mail", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          mailEnabled
          chatEnabled
        />,
      );
      // The ordering RULE: primary first, then the remaining workspace modes in
      // the default order spaces, chat, mail with the primary removed.
      expect(order()).toEqual(["Chat", "Spaces", "Mail", "Settings"]);
    });

    it("drops the Mail segment entirely when Mail is disabled, leaving three columns", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled={false}
          chatEnabled
        />,
      );
      expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Chat", "Settings"]);
      // The grid follows the segments RENDERED, so no empty cell is left where
      // the button used to be.
      const grid = screen
        .getByTestId("mode-switcher")
        .querySelector(".grid-cols-3");
      expect(grid).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-4"),
      ).toBeNull();
    });

    it("drops the Chat segment when Chat is disabled, leaving three columns", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled
          chatEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Mail", "Settings"]);
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-4"),
      ).toBeNull();
    });

    it("drops Mail even when Mail is the PRIMARY mode — the toggle wins over the order", () => {
      // The reachable combination: pick Mail as primary, then turn Mail off.
      // `primaryMode` says nothing about a mode that is not rendered, and the
      // rail must never offer a mode the person has disabled.
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled={false}
          chatEnabled
        />,
      );
      expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Chat", "Settings"]);
    });

    it("drops Chat even when Chat is the PRIMARY mode — the same rule, second mode", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          mailEnabled
          chatEnabled={false}
        />,
      );
      expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
      expect(order()).toEqual(["Spaces", "Mail", "Settings"]);
    });

    it("renders four segments in a FOUR-column grid and no grid-cols-3 anywhere", () => {
      // THE ANTI-4-IN-3 PIN. The column count used to be the binary
      // `segments.length === 2 ? "grid-cols-2" : "grid-cols-3"`, so a third
      // workspace mode silently produced four buttons in three columns: a
      // wrapped row with an empty cell, a correct DOM and a green build. This is
      // the assertion that expression exists to make impossible.
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="spaces"
          mailEnabled
          chatEnabled
        />,
      );
      expect(
        screen.getByTestId("mode-switcher").querySelectorAll("button"),
      ).toHaveLength(4);
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-4"),
      ).not.toBeNull();
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-3"),
      ).toBeNull();
    });

    it("drops both optional modes for a two-column rail with Settings still last", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="mail"
          mailEnabled={false}
          chatEnabled={false}
        />,
      );
      expect(order()).toEqual(["Spaces", "Settings"]);
      expect(
        screen.getByTestId("mode-switcher").querySelector(".grid-cols-2"),
      ).not.toBeNull();
    });

    it("routes the click on each segment to its own callback regardless of order", () => {
      // The regression this guards: with the segments reordered, a positional
      // handler (index-based rather than per-segment) would fire the WRONG
      // callback for a Chat-primary user.
      const onSelectSpaces = vi.fn();
      const onSelectMail = vi.fn();
      const onSelectChat = vi.fn();
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          primaryMode="chat"
          mailEnabled
          chatEnabled
          onSelectSpaces={onSelectSpaces}
          onSelectMail={onSelectMail}
          onSelectChat={onSelectChat}
          onToggleSettings={vi.fn()}
        />,
      );
      fireEvent.click(screen.getByRole("button", { name: "Chat" }));
      fireEvent.click(screen.getByRole("button", { name: "Mail" }));
      fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
      expect(onSelectChat).toHaveBeenCalledTimes(1);
      expect(onSelectMail).toHaveBeenCalledTimes(1);
      expect(onSelectSpaces).toHaveBeenCalledTimes(1);
    });
  });

  describe("aria-pressed across all three workspace modes", () => {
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
        "Mail=false",
        "Settings=false",
      ]);
      expect(
        screen.getByRole("button", { name: "Chat" }).className,
      ).toContain("bg-selected");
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
        "Mail=false",
        "Settings=true",
      ]);
    });

    it("honours an explicit modeOrder (e.g. Spaces, Mail, Chat) with Settings still last", () => {
      render(
        <ModeSwitcher
          mode="spaces"
          currentView="workspace"
          {...PROPS}
          modeOrder={["spaces", "mail", "chat"]}
          onSelectChat={vi.fn()}
        />,
      );
      expect(
        screen.getAllByRole("button").map((b) => b.getAttribute("aria-label")),
      ).toEqual(["Spaces", "Mail", "Chat", "Settings"]);
    });

    it("renders traffic-light dots (green working, blue notification, orange action) on the modes you are NOT in, with no spinners", () => {
      const { rerender } = render(
        <ModeSwitcher
          mode="spaces"
          currentView="settings"
          {...PROPS}
          spacesIndicator={null}
          chatIndicator={null}
          mailIndicator={null}
        />,
      );

      expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
      expect(screen.queryByTestId("chat-mode-dot")).toBeNull();
      expect(screen.queryByTestId("mail-mode-dot")).toBeNull();

      // Settings view: no workspace mode is the one you are in, so all show.
      rerender(
        <ModeSwitcher
          mode="spaces"
          currentView="settings"
          {...PROPS}
          spacesIndicator="working"
          chatIndicator="notification"
          mailIndicator="action"
        />,
      );

      const spacesDot = screen.getByTestId("spaces-mode-dot");
      const chatDot = screen.getByTestId("chat-mode-dot");
      const mailDot = screen.getByTestId("mail-mode-dot");

      expect(spacesDot.getAttribute("data-indicator")).toBe("working");
      expect(spacesDot.className).toContain("bg-success");
      expect(spacesDot.className).toContain("rounded-full");
      expect(spacesDot.className).toContain("absolute");
      expect(spacesDot.closest("button")).toBe(
        screen.getByRole("button", { name: "Spaces" }),
      );

      expect(chatDot.getAttribute("data-indicator")).toBe("notification");
      expect(chatDot.className).toContain("bg-icon-blue");
      expect(chatDot.closest("button")).toBe(
        screen.getByRole("button", { name: "Chat" }),
      );

      expect(mailDot.getAttribute("data-indicator")).toBe("action");
      expect(mailDot.className).toContain("bg-warning");
      expect(mailDot.closest("button")).toBe(
        screen.getByRole("button", { name: "Mail" }),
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
          chatIndicator="action"
          mailIndicator="notification"
        />,
      );
      expect(screen.queryByTestId("chat-mode-dot")).toBeNull();
      expect(screen.getByTestId("spaces-mode-dot")).toBeTruthy();
      expect(screen.getByTestId("mail-mode-dot")).toBeTruthy();
    });
  });
});
