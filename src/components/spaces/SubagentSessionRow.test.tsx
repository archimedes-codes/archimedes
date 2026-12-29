import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, act } from "@testing-library/react";
import type { SubagentEntry } from "../../store/subagents";
import { usePermissions } from "../../store/permissions";
import { useQueuedPrompts } from "../../store/queuedPrompts";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import { SubagentSessionRow } from "./SubagentSessionRow";

describe("SubagentSessionRow hover tooltip", () => {
  beforeEach(() => {
    resetStores();
  });

  const baseEntry: SubagentEntry = {
    sessionId: "sub-1",
    parentSessionId: "main-1",
    agentName: "reviewer",
    task: "Long multi-paragraph prompt body that should never appear in a native hover tooltip.",
    status: "running",
    startedAt: 1_000,
  };

  it("shows the session title on hover when the subagent has a title, never the raw task body", () => {
    useSessions.setState({
      sessions: [
        {
          sessionId: "sub-1",
          cwd: "/w/alpha",
          capabilities: {},
          archived: false,
          title: "Reviewing auth middleware",
        },
      ],
    });

    render(
      <SubagentSessionRow entry={baseEntry} active={false} onSelect={vi.fn()} />,
    );

    const row = screen.getByTestId("subagent-sidebar-row");
    const button = row.querySelector("button")!;
    expect(button.getAttribute("title")).toBe("Reviewing auth middleware");
    expect(button.getAttribute("title")).not.toContain("Long multi-paragraph");
  });

  it("falls back to agentName when the subagent has no title, never the raw task body", () => {
    render(
      <SubagentSessionRow entry={baseEntry} active={false} onSelect={vi.fn()} />,
    );

    const row = screen.getByTestId("subagent-sidebar-row");
    const button = row.querySelector("button")!;
    expect(button.getAttribute("title")).toBe("reviewer");
  });
});

describe("SubagentSessionRow — the trailing state glyph", () => {
  beforeEach(() => {
    resetStores();
  });

  const entry: SubagentEntry = {
    sessionId: "sub-1",
    parentSessionId: "main-1",
    agentName: "researcher",
    task: "do the thing",
    status: "completed",
    startedAt: 1_000,
  };

  it("draws the glyph AFTER the title, right-aligned like the parent row's", () => {
    // The glyph used to sit in a LEADING slot inside the open button, so this
    // row's spinner and the parent Session row's state (which the parent draws
    // at its right edge) sat at opposite ends of the pane. Both rows answer
    // "what is this doing?" in the same place now.
    const { container } = render(
      <SubagentSessionRow entry={entry} active={false} onSelect={vi.fn()} />,
    );
    const row = screen.getByTestId("subagent-sidebar-row");
    const button = row.querySelector("button")!;
    const glyph = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    // The indicator is NOT inside the open button any more…
    expect(button.contains(glyph)).toBe(false);
    // …its existing trailing slot is the row's last child when there are no
    // queue or Stop controls, and the open button comes before it.
    expect(row.lastElementChild).toBe(glyph.parentElement);
    expect(
      button.compareDocumentPosition(
        row.lastElementChild!,
      ) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // The title is still the button's own text — moving the glyph out did not
    // nest it inside the label.
    expect(button.textContent).toBe("researcher");
    expect(glyph.getAttribute("data-indicator")).toBe("idle");
    expect(container.querySelector("[data-braille-spinner]")).toBeNull();
  });

  it("uses green for running and blue for waiting without moving queue count or Stop", () => {
    useQueuedPrompts.setState({
      bySession: {
        "sub-1": [
          {
            id: "queued-1",
            text: "follow up",
            attachments: [],
            state: "queued",
          },
        ],
      },
    });
    const { rerender } = render(
      <SubagentSessionRow
        entry={{ ...entry, status: "running" }}
        active={false}
        onSelect={vi.fn()}
      />,
    );

    let row = screen.getByTestId("subagent-sidebar-row");
    let dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("working");
    expect(dot.className).toContain("bg-success");
    expect(row.querySelector("[data-braille-spinner]")).toBeNull();
    const queue = row.querySelector('[title="1 queued"]')!;
    const stop = row.querySelector('[aria-label="Stop researcher"]')!;
    expect(
      dot.compareDocumentPosition(queue) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      queue.compareDocumentPosition(stop) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    act(() => {
      usePermissions.setState({
        prompts: {
          "sub-1": [{ requestId: "p1", toolTitle: "Read file", options: [] }],
        },
      });
    });
    rerender(
      <SubagentSessionRow
        entry={{ ...entry, status: "running" }}
        active={false}
        onSelect={vi.fn()}
      />,
    );
    row = screen.getByTestId("subagent-sidebar-row");
    dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("attention");
    expect(dot.className).toContain("bg-attention");
    expect(row.querySelector('[data-dot="waiting"]')).toBeNull();
  });

  it("uses blue for a failed subagent and muted for a completed one in the same trailing slot", () => {
    const { rerender } = render(
      <SubagentSessionRow
        entry={{ ...entry, status: "failed" }}
        active={false}
        onSelect={vi.fn()}
      />,
    );

    let row = screen.getByTestId("subagent-sidebar-row");
    let dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("attention");
    expect(dot.className).toContain("bg-attention");
    expect(row.querySelector("svg")).toBeNull();

    rerender(
      <SubagentSessionRow entry={entry} active={false} onSelect={vi.fn()} />,
    );
    row = screen.getByTestId("subagent-sidebar-row");
    dot = row.querySelector('[data-testid="sidebar-session-indicator"]')!;
    expect(dot.getAttribute("data-indicator")).toBe("idle");
    expect(dot.className).toContain("bg-current/30");
    expect(row.lastElementChild).toBe(dot.parentElement);
  });
});

describe("SubagentSessionRow — an unnamed subagent", () => {
  beforeEach(() => {
    resetStores();
  });

  const unnamed: SubagentEntry = {
    sessionId: "sub-x",
    parentSessionId: "main-1",
    agentName: "",
    task: "do the thing",
    status: "running",
    startedAt: 1_000,
  };

  it("renders \"Subagent\" instead of an empty label", () => {
    // ADR 0020 lets the engine launch a child with no `agent` name, so
    // `agentName` arrives as `""` and the row used to render a blank line where
    // `Explore` or `Reviewer` belongs.
    render(<SubagentSessionRow entry={unnamed} active={false} onSelect={vi.fn()} />);
    const row = screen.getByTestId("subagent-sidebar-row");
    expect(row.textContent).toContain("Subagent");
    // Scoped: a running row also carries a Stop button, so a bare `getByRole`
    // would be a multiple-match throw. The OPEN button is the row's first.
    const open = row.querySelector("button") as HTMLElement;
    expect(open.getAttribute("title")).toBe("Subagent");
  });

  it("treats a WHITESPACE-ONLY name as unnamed too", () => {
    render(
      <SubagentSessionRow
        entry={{ ...unnamed, agentName: "   " }}
        active={false}
        onSelect={vi.fn()}
      />,
    );
    expect(screen.getByTestId("subagent-sidebar-row").textContent).toContain(
      "Subagent",
    );
  });
});
