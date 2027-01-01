import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import ToolsSection from "./ToolsSection";
import { makeSettings } from "@/test/fixtures/settings";

afterEach(cleanup);

describe("ToolsSection (Settings → Tools)", () => {
  it("shows all-enabled summary when enabledTools is empty and toggles individual tools", () => {
    const onToggleTool = vi.fn();
    render(
      <ToolsSection
        settings={makeSettings({ enabledTools: [] })}
        tools={["read", "edit", "bash"]}
        onToggleTool={onToggleTool}
      />,
    );

    expect(screen.getByText("All 3 tools enabled")).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: "Enable all tools" }),
    ).toBeNull();

    fireEvent.click(screen.getByLabelText("Enable tool bash"));
    expect(onToggleTool).toHaveBeenCalledWith("bash");
  });

  it("filters tools by name and offers Enable all tools reset when narrowed", () => {
    const onResetAll = vi.fn();
    render(
      <ToolsSection
        settings={makeSettings({ enabledTools: ["read"] })}
        tools={["read", "edit", "bash"]}
        onToggleTool={vi.fn()}
        onResetAll={onResetAll}
      />,
    );

    expect(screen.getByText("1 of 3 tools selected")).toBeTruthy();

    fireEvent.change(screen.getByRole("searchbox", { name: "Filter tools" }), {
      target: { value: "ba" },
    });
    expect(screen.getByLabelText("Enable tool bash")).toBeTruthy();
    expect(screen.queryByLabelText("Enable tool read")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Enable all tools" }));
    expect(onResetAll).toHaveBeenCalledTimes(1);
  });

  it("renders nothing while settings are loading", () => {
    const { container } = render(
      <ToolsSection settings={null} tools={[]} onToggleTool={vi.fn()} />,
    );
    expect(container.innerHTML).toBe("");
  });
});
