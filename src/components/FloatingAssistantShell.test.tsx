import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import {
  FloatingAssistantFab,
  type RecentAssistantSessionItem,
} from "./FloatingAssistantShell";

const RECENTS: RecentAssistantSessionItem[] = [
  { id: "s1", title: "Fold ADR 0093", subtitle: "2h" },
  { id: "s2", title: "Card #103", subtitle: "yesterday" },
];

function fab(overrides: Record<string, unknown> = {}) {
  const onResumeSession = vi.fn();
  const onNewSession = vi.fn();
  const onClick = vi.fn();
  const onHoverOpen = vi.fn();
  render(
    <FloatingAssistantFab
      testId="fab"
      label="Open Task Assistant"
      title="Task Assistant (⌘J)"
      recentSessions={RECENTS}
      onResumeSession={onResumeSession}
      onNewSession={onNewSession}
      onHoverOpen={onHoverOpen}
      onClick={onClick}
      {...overrides}
    />,
  );
  return { onResumeSession, onNewSession, onClick, onHoverOpen };
}

const menu = () => screen.queryByTestId("fab-recent-menu");

describe("FloatingAssistantFab — the M3 Expressive FAB menu", () => {
  it("the menu is CLOSED at rest: no hover, no focus", () => {
    fab();
    expect(menu()).toBeNull();
  });

  it("HOVER opens it, and the FAB says so with aria-expanded", () => {
    const { onHoverOpen } = fab();
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    expect(menu()).not.toBeNull();
    expect(onHoverOpen).toHaveBeenCalled();
    // A disclosure control that opens a popup owes assistive tech the state.
    expect(screen.getByTestId("fab").getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("fab").getAttribute("aria-haspopup")).toBe("menu");
  });

  it("it shows the 3 most recent sessions and nothing of the fourth", () => {
    fab({
      recentSessions: [
        ...RECENTS,
        { id: "s3", title: "Fourth" },
        { id: "s4", title: "Fifth" },
      ],
    });
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    expect(screen.getAllByTestId("fab-recent-item")).toHaveLength(3);
  });

  it("CLICKING an item resumes that session and closes the menu", () => {
    const { onResumeSession } = fab();
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    fireEvent.click(screen.getAllByTestId("fab-recent-item")[0]!);
    expect(onResumeSession).toHaveBeenCalledWith("s1");
    expect(menu()).toBeNull();
  });

  // THE KEYBOARD PATH. The items are real buttons, so they were already tabbable —
  // but a menu only a POINTER could open is unreachable, and this is the case that
  // proves the focus-within gate: the menu must be open BEFORE the keypress lands,
  // and must survive focus moving from the FAB onto an item.
  it("FOCUS opens it with NO pointer, and stays open while focus moves to an item", () => {
    fab();
    const fabButton = screen.getByTestId("fab");
    fireEvent.focus(fabButton);
    expect(menu()).not.toBeNull();

    // Focus moves INTO the menu: focus-within, so the menu must NOT close.
    const item = screen.getAllByTestId("fab-recent-item")[0]!;
    fireEvent.blur(fabButton, { relatedTarget: item });
    expect(menu()).not.toBeNull();
    expect(fabButton.getAttribute("aria-expanded")).toBe("true");
  });

  it("focus LEAVING the widget entirely closes it", () => {
    fab();
    const fabButton = screen.getByTestId("fab");
    fireEvent.focus(fabButton);
    expect(menu()).not.toBeNull();
    // relatedTarget null = focus went to the document, which is a leave too.
    fireEvent.blur(fabButton, { relatedTarget: null });
    expect(menu()).toBeNull();
  });

  it("a DISABLED FAB opens nothing, on hover or on focus", () => {
    fab({ disabled: true });
    const fabButton = screen.getByTestId("fab");
    fireEvent.mouseEnter(fabButton);
    expect(menu()).toBeNull();
    fireEvent.focus(fabButton);
    expect(menu()).toBeNull();
  });

  it("NO resume callback means NO menu, even with sessions to show", () => {
    fab({ onResumeSession: undefined });
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    // An empty menu with nothing it could do is worse than no affordance.
    expect(menu()).toBeNull();
  });

  it("the menu is a real menu: one `menu` role owning only `menuitem` children", () => {
    fab();
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    const open = menu()!;
    expect(open.getAttribute("role")).toBe("menu");
    expect(open.getAttribute("aria-label")).toBe("Recent sessions");
    // `role="menu"` with non-menuitem children is an invalid menu, so pin the
    // invariant rather than the count: every control inside is a menuitem.
    const controls = Array.from(open.querySelectorAll("button"));
    expect(controls.length).toBeGreaterThan(0);
    for (const control of controls) {
      expect(control.getAttribute("role")).toBe("menuitem");
    }
  });

  it("the WORKING dot is a separate signal from the menu, and is not announced", () => {
    fab({ working: true });
    const dot = screen.getByTestId("fab-working");
    expect(dot.getAttribute("aria-hidden")).toBe("true");
    // …and it is present whether or not the menu is open.
    expect(menu()).toBeNull();
    fireEvent.mouseEnter(screen.getByTestId("fab"));
    expect(screen.getByTestId("fab-working")).toBeTruthy();
  });
});