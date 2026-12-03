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
});
