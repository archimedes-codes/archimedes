import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import StartupSection from "./StartupSection";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";

const renderSection = (
  settings: Partial<AppSettings> = {},
  platform: string | null = "macos",
) => {
  const onSave = vi.fn();
  render(
    <StartupSection
      settings={makeSettings(settings)}
      onSave={onSave}
      platform={platform}
    />,
  );
  return onSave;
};

afterEach(() => {
  cleanup();
});

describe("StartupSection — hide-to-tray (D5) & start-at-login (#106)", () => {
  it("renders closeToTray from the stored value, OFF on a default document", () => {
    renderSection();
    expect(
      screen
        .getByRole("switch", { name: "Hide to tray instead of quitting" })
        .getAttribute("aria-checked"),
    ).toBe("false");

    cleanup();
    renderSection({ closeToTray: true });
    expect(
      screen
        .getByRole("switch", { name: "Hide to tray instead of quitting" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("saves closeToTray — and ONLY closeToTray — when flipped", () => {
    const onSave = renderSection({ closeToTray: false });
    fireEvent.click(
      screen.getByRole("switch", { name: "Hide to tray instead of quitting" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ closeToTray: true });

    cleanup();
    const offSaver = renderSection({ closeToTray: true });
    fireEvent.click(
      screen.getByRole("switch", { name: "Hide to tray instead of quitting" }),
    );
    expect(offSaver).toHaveBeenCalledTimes(1);
    expect(offSaver).toHaveBeenCalledWith({ closeToTray: false });
  });

  it("explains what turning hide-to-tray on does and how to quit from the tray", () => {
    renderSection();
    const row = screen
      .getByRole("switch", { name: "Hide to tray instead of quitting" })
      .closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("hides it to the system tray");
    expect(text).toContain("tray's menu");
  });

  it("renders startAtLogin OFF by default and emits narrow patches on toggle", () => {
    const onSave = renderSection({ startAtLogin: false });
    const toggle = screen.getByRole("switch", { name: "Start at login" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(onSave).toHaveBeenCalledWith({ startAtLogin: true });

    cleanup();
    const offSave = renderSection({ startAtLogin: true });
    fireEvent.click(screen.getByRole("switch", { name: "Start at login" }));
    expect(offSave).toHaveBeenCalledWith({ startAtLogin: false });
  });

  it("renders nothing while settings are loading", () => {
    const { container } = render(
      <StartupSection settings={null} onSave={vi.fn()} />,
    );
    expect(container.innerHTML).toBe("");
  });
});
