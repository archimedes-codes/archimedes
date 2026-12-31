import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import GeneralSection from "./GeneralSection";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";

const renderSection = (
  settings: Partial<AppSettings> = {},
  onRunOnboarding?: () => void,
) => {
  const onSave = vi.fn();
  render(
    <GeneralSection
      settings={makeSettings(settings)}
      models={[]}
      onSave={onSave}
      onRunOnboarding={onRunOnboarding}
    />,
  );
  return onSave;
};

afterEach(() => {
  cleanup();
});

describe("GeneralSection — focused on session naming and onboarding", () => {
  it("does not duplicate mode, notification, startup, or tool controls moved to dedicated sections", () => {
    renderSection({ chatEnabled: true });
    expect(
      screen.queryByRole("switch", { name: "Show Chat in the mode switcher" }),
    ).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Primary mode" })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Alert sound" })).toBeNull();
    expect(
      screen.queryByRole("switch", { name: "Hide to tray instead of quitting" }),
    ).toBeNull();
    expect(
      screen.queryByRole("switch", { name: "Start at login" }),
    ).toBeNull();
    expect(screen.queryByText("Enabled tools")).toBeNull();
  });

  it("toggles automatic session naming with a narrow patch", () => {
    const onSave = renderSection({ sessionNamingEnabled: true });
    fireEvent.click(
      screen.getByRole("switch", { name: "Name sessions automatically" }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ sessionNamingEnabled: false });
  });

  it("calls onRunOnboarding when clicking Run onboarding", () => {
    const onRunOnboarding = vi.fn();
    renderSection({}, onRunOnboarding);
    fireEvent.click(screen.getByRole("button", { name: "Run onboarding" }));
    expect(onRunOnboarding).toHaveBeenCalledTimes(1);
  });

  it("renders nothing while the document is still loading", () => {
    const { container } = render(
      <GeneralSection settings={null} models={[]} onSave={vi.fn()} />,
    );
    expect(container.innerHTML).toBe("");
  });
});
