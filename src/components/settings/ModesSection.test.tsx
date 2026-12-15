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

  it("renders both modes in default order with Spaces enabled/primary and Chat on", () => {
    renderSection();

    const rows = Array.from(
      document.querySelectorAll('[data-testid^="mode-row-"]'),
    ).map((el) => el.getAttribute("data-testid"));
    expect(rows).toEqual(["mode-row-spaces", "mode-row-chat"]);

    const spacesSwitch = screen.getByRole("switch", {
      name: "Spaces mode always enabled",
    });
    expect(spacesSwitch.getAttribute("aria-checked")).toBe("true");
    expect(spacesSwitch.hasAttribute("disabled")).toBe(true);

    expect(
      screen
        .getByRole("switch", { name: "Show Chat in the mode switcher" })
        .getAttribute("aria-checked"),
    ).toBe("true");

    expect(
      within(screen.getByTestId("mode-row-spaces")).getByText("Primary"),
    ).toBeTruthy();
  });

  it("toggles Chat visibility without rewriting primaryMode or modeOrder", () => {
    const onSave = renderSection({
      chatEnabled: true,
      primaryMode: "chat",
      modeOrder: ["chat", "spaces"],
    });

    fireEvent.click(
      screen.getByRole("switch", { name: "Show Chat in the mode switcher" }),
    );
    expect(onSave).toHaveBeenNthCalledWith(1, { chatEnabled: false });
  });

  it("reorders modes with Move up / Move down and saves both modeOrder and primaryMode", () => {
    const onSave = renderSection({ chatEnabled: true });

    // Top row cannot move up; bottom row cannot move down.
    expect(
      screen.getByRole("button", { name: "Move Spaces up" }).hasAttribute("disabled"),
    ).toBe(true);
    expect(
      screen.getByRole("button", { name: "Move Chat down" }).hasAttribute("disabled"),
    ).toBe(true);

    // Move Chat up (index 1 → 0): ["chat", "spaces"], primary becomes "chat".
    fireEvent.click(screen.getByRole("button", { name: "Move Chat up" }));
    expect(onSave).toHaveBeenNthCalledWith(1, {
      modeOrder: ["chat", "spaces"],
      primaryMode: "chat",
    });
  });

  it("marks the first ENABLED mode as Primary when the top mode is hidden", () => {
    renderSection({
      chatEnabled: false,
      modeOrder: ["chat", "spaces"],
      primaryMode: "chat",
    });

    // The order is the person's, so `mode-row-chat` still renders — hidden, not
    // absent — and `Spaces` is the one carrying the Primary badge because it is
    // the only enabled mode left.
    expect(
      within(screen.getByTestId("mode-row-chat")).queryByText("Primary"),
    ).toBeNull();
    expect(
      within(screen.getByTestId("mode-row-chat")).getByText("Hidden"),
    ).toBeTruthy();
    expect(
      within(screen.getByTestId("mode-row-spaces")).getByText("Primary"),
    ).toBeTruthy();
  });

  it("renders nothing while settings are still loading", () => {
    const { container } = render(
      <ModesSection settings={null} onSave={vi.fn()} />,
    );
    expect(container.firstChild).toBeNull();
  });
});