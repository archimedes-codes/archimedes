import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import SpacesSection from "./SpacesSection";
import { makeSettings } from "@/test/fixtures/settings";
import { resetStores } from "@/test/resetStores";

afterEach(() => {
  cleanup();
  resetStores();
});

describe("SpacesSection (Settings → Spaces)", () => {
  it("toggles defaultTrustNewSpaces and shows a visible warning indicator when enabled", () => {
    const onSave = vi.fn();
    render(
      <SpacesSection
        settings={makeSettings({ defaultTrustNewSpaces: false })}
        onSave={onSave}
      />,
    );

    expect(screen.queryByText("Prompts skipped")).toBeNull();
    fireEvent.click(
      screen.getByRole("switch", { name: "Trust new Spaces by default" }),
    );
    expect(onSave).toHaveBeenCalledWith({ defaultTrustNewSpaces: true });

    cleanup();
    render(
      <SpacesSection
        settings={makeSettings({ defaultTrustNewSpaces: true })}
        onSave={vi.fn()}
      />,
    );
    expect(screen.getByText("Prompts skipped")).toBeTruthy();
  });

  it("navigates to Permissions, Tools, and Detached sessions via related links", () => {
    const onNavigate = vi.fn();
    render(
      <SpacesSection
        settings={makeSettings()}
        onSave={vi.fn()}
        onNavigate={onNavigate}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Permissions" }));
    expect(onNavigate).toHaveBeenCalledWith("permissions");

    fireEvent.click(screen.getByRole("button", { name: "Tools" }));
    expect(onNavigate).toHaveBeenCalledWith("tools");

    fireEvent.click(screen.getByRole("button", { name: "View" }));
    expect(onNavigate).toHaveBeenCalledWith("sessions");
  });
});
