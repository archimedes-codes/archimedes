import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";
import ModesSection from "./ModesSection";

function renderSection(overrides: Partial<AppSettings> = {}) {
  const onSave = vi.fn();
  render(<ModesSection settings={makeSettings(overrides)} onSave={onSave} />);
  return onSave;
}

describe("ModesSection (Settings → Modes)", () => {
  afterEach(() => {
    cleanup();
  });

  it("renders all three modes in default order with Spaces enabled/primary, Mail off, and Chat on", () => {
    renderSection();

    const rows = Array.from(
      document.querySelectorAll('[data-testid^="mode-row-"]'),
    ).map((el) => el.getAttribute("data-testid"));
    expect(rows).toEqual(["mode-row-spaces", "mode-row-chat", "mode-row-mail"]);

    const spacesSwitch = screen.getByRole("switch", {
      name: "Spaces mode always enabled",
    });
    expect(spacesSwitch.getAttribute("aria-checked")).toBe("true");
    expect(spacesSwitch.hasAttribute("disabled")).toBe(true);

    expect(
      screen
        .getByRole("switch", { name: "Show Mail in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("false");
    expect(
      screen
        .getByRole("switch", { name: "Show Chat in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("true");

    expect(
      within(screen.getByTestId("mode-row-spaces")).getByText("Primary"),
    ).toBeTruthy();
    expect(
      within(screen.getByTestId("mode-row-mail")).getByText("Hidden"),
    ).toBeTruthy();
  });

  it("toggles Mail and Chat visibility without rewriting primaryMode or modeOrder", () => {
    const onSave = renderSection({
      mailModeEnabled: true,
      chatEnabled: true,
      primaryMode: "chat",
      modeOrder: ["chat", "mail", "spaces"],
    });

    fireEvent.click(
      screen.getByRole("switch", { name: "Show Mail in the mode switcher" }),
    );
    expect(onSave).toHaveBeenNthCalledWith(1, { mailModeEnabled: false });

    fireEvent.click(
      screen.getByRole("switch", { name: "Show Chat in the mode switcher" }),
    );
    expect(onSave).toHaveBeenNthCalledWith(2, { chatEnabled: false });
  });

  it("reorders modes with Move up / Move down and saves both modeOrder and primaryMode", () => {
    const onSave = renderSection({ mailModeEnabled: true, chatEnabled: true });

    // Top row cannot move up; bottom row cannot move down.
    expect(
      screen.getByRole("button", { name: "Move Spaces up" }).hasAttribute("disabled"),
    ).toBe(true);
    expect(
      screen.getByRole("button", { name: "Move Mail down" }).hasAttribute("disabled"),
    ).toBe(true);

    // Move Chat up (index 1 → 0): ["chat", "spaces", "mail"], primary becomes "chat".
    fireEvent.click(screen.getByRole("button", { name: "Move Chat up" }));
    expect(onSave).toHaveBeenNthCalledWith(1, {
      modeOrder: ["chat", "spaces", "mail"],
      primaryMode: "chat",
    });

    // Move Mail up (index 2 → 1): ["spaces", "mail", "chat"], primary stays "spaces".
    fireEvent.click(screen.getByRole("button", { name: "Move Mail up" }));
    expect(onSave).toHaveBeenNthCalledWith(2, {
      modeOrder: ["spaces", "mail", "chat"],
      primaryMode: "spaces",
    });
  });

  it("marks the first ENABLED mode as Primary when the top mode is hidden", () => {
    renderSection({
      mailModeEnabled: false,
      chatEnabled: true,
      modeOrder: ["mail", "chat", "spaces"],
      primaryMode: "mail",
    });

    expect(
      within(screen.getByTestId("mode-row-chat")).getByText("Primary"),
    ).toBeTruthy();
    expect(
      within(screen.getByTestId("mode-row-mail")).queryByText("Primary"),
    ).toBeNull();
  });

  it("renders nothing while settings are still loading", () => {
    const { container } = render(
      <ModesSection settings={null} onSave={vi.fn()} />,
    );
    expect(container.firstChild).toBeNull();
  });
});
