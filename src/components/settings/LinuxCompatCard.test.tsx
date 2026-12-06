import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import GeneralSection from "./GeneralSection";
import type { AppSettings } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";

const renderSection = (
  platform: string | null,
  settings: Partial<AppSettings> = {},
) => {
  const onSave = vi.fn();
  render(
    <GeneralSection
      settings={makeSettings(settings)}
      models={[]}
      tools={[]}
      onSave={onSave}
      onToggleTool={vi.fn()}
      platform={platform}
    />,
  );
  return onSave;
};

afterEach(cleanup);

describe("Linux compatibility card", () => {
  it.each(["macos", "windows", null])("is absent on %s", (platform) => {
    renderSection(platform);
    expect(screen.queryByRole("combobox", { name: "Display backend" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Disable WebKit compositing" })).toBeNull();
  });

  it("renders on linux from a document with no `linux` key", () => {
    renderSection("linux");
    const trigger = screen.getByRole("combobox", { name: "Display backend" });
    expect(trigger.querySelector("[data-slot=select-value]")?.textContent).toBe("Automatic");
    expect(screen.getByRole("combobox", { name: "WebKit renderer" })).toBeTruthy();
  });

  it("saves the whole linux block with only the changed field altered", () => {
    const onSave = renderSection("linux", {
      linux: { displayBackend: "auto", webkitRenderer: "shm", disableCompositing: false },
    });
    fireEvent.click(screen.getByRole("combobox", { name: "Display backend" }));
    fireEvent.click(screen.getByRole("option", { name: "Force X11 (XWayland)" }));
    expect(onSave).toHaveBeenCalledWith({
      linux: { displayBackend: "x11", webkitRenderer: "shm", disableCompositing: false },
    });
  });

  it("toggles compositing", () => {
    const onSave = renderSection("linux");
    fireEvent.click(screen.getByRole("switch", { name: "Disable WebKit compositing" }));
    expect(onSave).toHaveBeenCalledWith({
      linux: { displayBackend: "auto", webkitRenderer: "default", disableCompositing: true },
    });
  });
});
