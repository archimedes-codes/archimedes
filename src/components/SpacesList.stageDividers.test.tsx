import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import SpacesList from "./SpacesList";
import { useSessions } from "../store/sessions";
import { useTasks } from "../store/tasks";
import { resetStores } from "../test/resetStores";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    listModels: vi.fn().mockResolvedValue([]),
    listTools: vi.fn().mockResolvedValue([]),
    getBoard: vi.fn().mockResolvedValue([]),
  };
});

const SPACE = "/w/alpha";

function seedSessions(ids: string[], titles: Record<string, string>) {
  useSessions.setState({
    spaces: [{ path: SPACE, createdAt: 1, lastOpenedAt: 1, trusted: false }],
    activeSpacePath: SPACE,
    activeSessionId: ids[0] ?? null,
    sessions: ids.map((id) => ({
      sessionId: id,
      cwd: SPACE,
      capabilities: {},
      archived: false,
      title: titles[id],
    })),
    historySessions: [],
    archivedSessions: [],
    sessionOrder: Object.fromEntries(ids.map((id, i) => [id, i])),
  });
}

describe("SpacesList — stage separators", () => {
  beforeEach(() => {
    resetStores();
    useTasks.getState().reset();
  });

  it("renders no stage dividers when no session has a stage slug", () => {
    seedSessions(["s1", "s2"], { s1: "First", s2: "Second" });
    render(<SpacesList />);
    expect(screen.queryByTestId("session-stage-divider")).toBeNull();
  });

  it("groups sessions under horizontal stage dividers in board column order with General last", () => {
    seedSessions(["s-gen", "s-imp", "s-res", "s-spec"], {
      "s-gen": "Ad-hoc chat",
      "s-imp": "Implement feature",
      "s-res": "Research options",
      "s-spec": "Specify plan",
    });
    useSessions.setState({
      taskNumbers: {
        "s-imp": { number: 68, stageSlug: "implement" },
        "s-res": { number: 68, stageSlug: "research" },
        "s-spec": { number: 68, stageSlug: "specify" },
      },
    });
    useTasks.setState({
      boardsBySpace: {
        [SPACE]: [
          { stage: { slug: "research", label: "Research", sortOrder: 0 } as never, tasks: [] },
          { stage: { slug: "specify", label: "Specify", sortOrder: 1 } as never, tasks: [] },
          { stage: { slug: "implement", label: "Implement", sortOrder: 2 } as never, tasks: [] },
          { stage: { slug: "done", label: "Done", sortOrder: 3 } as never, tasks: [] },
        ],
      },
    });

    render(<SpacesList />);

    const dividers = screen.getAllByTestId("session-stage-divider");
    expect(dividers.map((d) => d.textContent)).toEqual([
      "Research",
      "Specify",
      "Implement",
      "General",
    ]);

    // Rows follow the left-to-right stage order in the DOM.
    const orderedTexts = [
      "Research options",
      "Specify plan",
      "Implement feature",
      "Ad-hoc chat",
    ];
    for (let i = 0; i < orderedTexts.length - 1; i++) {
      const a = screen.getByText(orderedTexts[i]!);
      const b = screen.getByText(orderedTexts[i + 1]!);
      expect(
        a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    }
  });

  it("aligns the Archived toggle row with the same gap-2 and h-8 rhythm as sidebar commands", () => {
    seedSessions(["s1"], { s1: "One" });
    render(<SpacesList />);
    const archivedToggle = screen.getByRole("button", { name: /Archived/ });
    expect(archivedToggle.className).toContain("gap-2");
    expect(archivedToggle.className).toContain("h-8");
  });
});
