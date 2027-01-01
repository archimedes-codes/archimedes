import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import NotificationsSection from "./NotificationsSection";
import { alertSoundUrl, playAlertCue } from "@/lib/alertSound";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";

vi.mock("@/lib/alertSound", async () => {
  const actual = await vi.importActual<typeof import("@/lib/alertSound")>(
    "@/lib/alertSound",
  );
  return { ...actual, playAlertCue: vi.fn() };
});

const renderSection = (settings: Partial<AppSettings> = {}) => {
  const onSave = vi.fn();
  render(
    <NotificationsSection settings={makeSettings(settings)} onSave={onSave} />,
  );
  return onSave;
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("NotificationsSection — Attention alerts & Alert sound (ADR 0133)", () => {
  it("toggles attention alerts with a narrow patch", () => {
    const onSave = renderSection({ attentionAlertsEnabled: true });
    fireEvent.click(
      screen.getByRole("switch", {
        name: "Alert when the app is waiting on you",
      }),
    );
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ attentionAlertsEnabled: false });
  });

  it("updates delay before alerting and renders an off-list stored delay", () => {
    const onSave = renderSection({ attentionAlertDelaySecs: 15 });
    fireEvent.click(
      screen.getByRole("combobox", { name: "Delay before alerting" }),
    );
    fireEvent.click(screen.getByRole("option", { name: "30s" }));
    expect(onSave).toHaveBeenCalledWith({ attentionAlertDelaySecs: 30 });

    cleanup();
    renderSection({ attentionAlertDelaySecs: 45 });
    expect(
      screen
        .getByRole("combobox", { name: "Delay before alerting" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("45s");
  });

  it("shows Alert from the default document, and offers all six labels in order", () => {
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "Alert sound" });
    expect(
      trigger.querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("Alert");
    fireEvent.click(trigger);
    expect(
      screen.getAllByRole("option").map((o) => o.textContent ?? ""),
    ).toEqual([
      "System default",
      "None",
      "Message pop",
      "Chime",
      "Mention",
      "Alert",
    ]);
  });

  it("emits ONLY attentionAlertSound on change, and plays the picked cue immediately", () => {
    const onSave = renderSection();
    fireEvent.click(screen.getByRole("combobox", { name: "Alert sound" }));
    fireEvent.click(screen.getByRole("option", { name: "Chime" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({ attentionAlertSound: "chime" });
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("chime");
  });

  it("plays the STORED clip when Preview is pressed, without saving anything", () => {
    const onSave = renderSection({ attentionAlertSound: "alert" });
    fireEvent.click(screen.getByRole("button", { name: "Play preview" }));
    expect(playAlertCue).toHaveBeenCalledTimes(1);
    expect(playAlertCue).toHaveBeenCalledWith("alert");
    expect(onSave).not.toHaveBeenCalled();
  });

  it("renders a stored id outside the five as stored, not as an empty trigger", () => {
    renderSection({ attentionAlertSound: "bell" });
    expect(
      screen
        .getByRole("combobox", { name: "Alert sound" })
        .querySelector("[data-slot=select-value]")?.textContent,
    ).toBe("bell");
  });

  it("disables Preview for none and system and says so", () => {
    for (const sound of ["none", "system"]) {
      renderSection({ attentionAlertSound: sound });
      const button = screen.getByRole("button", { name: "No sound to preview" });
      expect(button.hasAttribute("disabled")).toBe(true);
      expect(screen.queryByRole("button", { name: "Play preview" })).toBeNull();
      cleanup();
    }
  });

  it("disables Preview for an id outside the five too", () => {
    renderSection({ attentionAlertSound: "bell" });
    expect(alertSoundUrl("bell")).toBeUndefined();
    const button = screen.getByRole("button", { name: "No sound to preview" });
    expect(button.hasAttribute("disabled")).toBe(true);
    fireEvent.click(button);
    expect(playAlertCue).not.toHaveBeenCalled();
  });

  it("says the app plays the cue and that the preview is the shipped file", () => {
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "Alert sound" });
    const row = trigger.closest(".border-t");
    expect(row).toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("plays");
    expect(text).toContain("preview");
  });

  it("renders nothing while settings are loading", () => {
    const { container } = render(
      <NotificationsSection settings={null} onSave={vi.fn()} />,
    );
    expect(container.innerHTML).toBe("");
  });
});
