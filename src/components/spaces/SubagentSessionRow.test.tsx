import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import type { SubagentEntry } from "../../store/subagents";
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
    // The glyph is NOT inside the open button any more…
    expect(button.contains(container.querySelector(".size-4.shrink-0"))).toBe(
      false,
    );
    // …it is the row's LAST child, and the open button comes before it.
    expect(row.lastElementChild).toBe(row.querySelector(".size-4.shrink-0"));
    expect(
      button.compareDocumentPosition(
        row.lastElementChild!,
      ) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // The title is still the button's own text — moving the glyph out did not
    // nest it inside the label.
    expect(button.textContent).toBe("researcher");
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
