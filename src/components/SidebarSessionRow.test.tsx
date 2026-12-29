import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { SidebarArchivedSessionRow, SidebarSessionRow } from "./SidebarSessionRow";

const noop = () => {};

describe("SidebarSessionRow traffic lights", () => {
  it("uses a green working dot in the state slot and no spinner for running rows", () => {
    render(
      <SidebarSessionRow
        title="Running session"
        active={false}
        time="now"
        status="running"
        isLive
        inTurn
        onOpen={noop}
      />,
    );

    const row = screen.getByText("Running session").closest('[role="button"]')!;
    const dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("working");
    expect(dot.className).toContain("bg-success");
    expect(row.querySelector("[data-braille-spinner]")).toBeNull();
    expect(row.textContent).toBe("Running session");
    expect(row.lastElementChild).toBe(dot);
  });

  it("uses a blue attention dot in the state slot for waiting rows", () => {
    render(
      <SidebarSessionRow
        title="Waiting session"
        active={false}
        time="1h"
        status="waiting"
        isLive
        inTurn
        onOpen={noop}
      />,
    );

    const row = screen.getByText("Waiting session").closest('[role="button"]')!;
    const dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("attention");
    expect(dot.className).toContain("bg-attention");
    expect(row.querySelector('[data-dot="waiting"]')).toBeNull();
    expect(row.textContent).toBe("Waiting session");
  });

  it("keeps an idle timestamp beside one muted dot in a single trailing cluster", () => {
    render(
      <SidebarSessionRow
        title="Idle session"
        active={false}
        time="1h"
        status="stored"
        isLive={false}
        inTurn={false}
        onOpen={noop}
        onArchive={noop}
      />,
    );

    const row = screen.getByText("Idle session").closest('[role="button"]')!;
    const dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    const cluster = dot.parentElement!;
    expect(dot.getAttribute("data-indicator")).toBe("idle");
    expect(dot.className).toContain("bg-current/30");
    expect(cluster.parentElement).toBe(row);
    expect(cluster.textContent).toBe("1h");
    expect(cluster.className).toContain("group-hover:hidden");
    expect(row.children).toHaveLength(3);
    expect(row.children[1]).toBe(cluster);
    expect(row.lastElementChild!.getAttribute("aria-label")).toBe(
      "Archive Idle session",
    );
  });

  it("does not add an indicator to the archived-row DOM", () => {
    render(
      <SidebarArchivedSessionRow
        title="Archived session"
        active={false}
        time="1h"
        onOpen={noop}
        onUnarchive={noop}
        onDelete={noop}
      />,
    );

    const row = screen.getByText("Archived session").closest('[role="button"]')!;
    expect(row.querySelector('[data-testid="sidebar-session-indicator"]')).toBeNull();
    expect(row.children).toHaveLength(4);
    expect(row.textContent).toBe("Archived session1h");
    expect(row.children[1].className).toBe("group-hover:hidden");
    expect(row.children[1].textContent).toBe("1h");
    expect(row.lastElementChild!.getAttribute("aria-label")).toBe(
      "Delete Archived session",
    );
  });
});
