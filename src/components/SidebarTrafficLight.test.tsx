import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { SidebarTrafficLight } from "./SidebarTrafficLight";

describe("SidebarTrafficLight", () => {
  it("renders the sidebar-only working traffic light", () => {
    render(<SidebarTrafficLight indicator="working" />);

    const dot = screen.getByTestId("sidebar-session-indicator");
    expect(dot.getAttribute("data-indicator")).toBe("working");
    expect(dot.className).toContain("bg-success");
    expect(dot.getAttribute("aria-hidden")).toBe("true");
  });

  it("renders the sidebar-only attention traffic light", () => {
    render(<SidebarTrafficLight indicator="attention" />);

    const dot = screen.getByTestId("sidebar-session-indicator");
    expect(dot.getAttribute("data-indicator")).toBe("attention");
    expect(dot.className).toContain("bg-attention");
  });

  it("renders a muted idle dot without adding the idle variant to the shared tab type", () => {
    render(<SidebarTrafficLight indicator="idle" />);

    const dot = screen.getByTestId("sidebar-session-indicator");
    expect(dot.getAttribute("data-indicator")).toBe("idle");
    expect(dot.className).toContain("bg-current/30");
  });
});
