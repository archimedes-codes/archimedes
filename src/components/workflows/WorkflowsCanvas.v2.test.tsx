import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";

import type { StageWithTasks, WorkflowGraphDto } from "../../lib/tauri";
import { useSessions } from "../../store/sessions";
import { useTasks } from "../../store/tasks";
import { useWorkflowGraph } from "../../store/workflowGraph";
import WorkflowsCanvas from "./WorkflowsCanvas";

const mockGetWorkflowGraph = vi.fn();
const mockUpdateWorkflowEdge = vi.fn();
const mockCloseWorkflowLoop = vi.fn();

if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class ResizeObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
}

vi.mock("../../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../lib/tauri")>("../../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn().mockResolvedValue([]),
    getBoardStrict: vi.fn().mockResolvedValue(false),
    getAutoGuards: vi.fn().mockResolvedValue({ maxSteps: null, ceilingUsd: null }),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi.fn().mockResolvedValue([]),
    getWorkflowGraph: (...args: unknown[]) => mockGetWorkflowGraph(...args),
    updateWorkflowEdge: (...args: unknown[]) => mockUpdateWorkflowEdge(...args),
    closeWorkflowLoop: (...args: unknown[]) => mockCloseWorkflowLoop(...args),
  };
});

const SPACE = "/w/v2";

function makeColumns(): StageWithTasks[] {
  return [
    {
      stage: {
        spacePath: SPACE,
        slug: "backlog",
        label: "Backlog",
        sortOrder: 0,
        onEnter: "none",
        onEnterSkill: null,
        nextSlugs: ["research"],
        nextOutcomes: null,
        auto: false,
        promptPrefix: null,
        positionX: 0,
        positionY: 0,
      },
      tasks: [],
    },
    {
      stage: {
        spacePath: SPACE,
        slug: "research",
        label: "Research",
        sortOrder: 1,
        onEnter: "none",
        onEnterSkill: "research",
        nextSlugs: ["done"],
        nextOutcomes: null,
        auto: true,
        promptPrefix: null,
        positionX: 340,
        positionY: 0,
      },
      tasks: [],
    },
    {
      stage: {
        spacePath: SPACE,
        slug: "done",
        label: "Done",
        sortOrder: 2,
        onEnter: "none",
        onEnterSkill: null,
        nextSlugs: ["archive"],
        nextOutcomes: null,
        auto: true,
        promptPrefix: null,
        positionX: 680,
        positionY: 0,
      },
      tasks: [],
    },
    {
      stage: {
        spacePath: SPACE,
        slug: "archive",
        label: "Archive",
        sortOrder: 3,
        onEnter: "none",
        onEnterSkill: null,
        nextSlugs: [],
        nextOutcomes: null,
        auto: false,
        promptPrefix: null,
        positionX: 1020,
        positionY: 0,
      },
      tasks: [],
    },
  ];
}

function makeV2Graph(withLoop = false): WorkflowGraphDto {
  return {
    edges: [
      {
        id: "edg_1",
        spacePath: SPACE,
        sourceKind: "stage",
        sourceId: "research",
        sourcePort: "out",
        targetKind: "stage",
        targetId: "done",
        sortOrder: 0,
        auto: true,
        outcome: null,
        sessionMode: "compact",
      },
      {
        id: "edg_2",
        spacePath: SPACE,
        sourceKind: "stage",
        sourceId: "done",
        sourcePort: "out",
        targetKind: "action",
        targetId: "act_then",
        sortOrder: 0,
        auto: true,
        outcome: null,
        sessionMode: "new",
      },
      {
        id: "edg_3",
        spacePath: SPACE,
        sourceKind: "action",
        sourceId: "act_then",
        sourcePort: "1",
        targetKind: "stage",
        targetId: "archive",
        sortOrder: 0,
        auto: true,
        outcome: null,
        sessionMode: "new",
      },
      {
        id: "edg_4",
        spacePath: SPACE,
        sourceKind: "action",
        sourceId: "act_then",
        sourcePort: "2",
        targetKind: "action",
        targetId: "act_pull",
        sortOrder: 1,
        auto: true,
        outcome: null,
        sessionMode: "new",
      },
    ],
    actions: [
      {
        id: "act_then",
        spacePath: SPACE,
        kind: "sequence",
        label: "Then",
        configJson: JSON.stringify({ ports: 2 }),
        positionX: 680,
        positionY: 160,
      },
      {
        id: "act_pull",
        spacePath: SPACE,
        kind: "pull_next",
        label: "Pull backlog",
        configJson: JSON.stringify({
          sourceStageSlug: "backlog",
          targetStageSlug: "research",
          maxTasks: 5,
        }),
        positionX: 1020,
        positionY: 160,
      },
    ],
    activeLoop: withLoop
      ? {
          id: "loop_1",
          spacePath: SPACE,
          actionId: "act_pull",
          startedAt: Date.now(),
          finishedAt: null,
          tasksCompleted: 2,
          consecutiveFailures: 0,
          totalSteps: 4,
          totalCostUsd: 0.42,
          stopReason: null,
        }
      : null,
  };
}

describe("WorkflowsCanvas v2 — edge rules, Action nodes, and Ralph loop", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSessions.setState({ activeSpacePath: SPACE });
    useTasks.setState({
      boardsBySpace: { [SPACE]: makeColumns() },
      error: null,
    });
    const graph = makeV2Graph(false);
    mockGetWorkflowGraph.mockResolvedValue(graph);
    mockUpdateWorkflowEdge.mockResolvedValue(graph.edges[0]);
    mockCloseWorkflowLoop.mockResolvedValue(undefined);
    useWorkflowGraph.setState({
      graphBySpace: { [SPACE]: graph },
      loadingBySpace: {},
      error: null,
    });
  });

  it("renders Then and Pull next Action nodes on the canvas", async () => {
    render(<WorkflowsCanvas />);
    expect(await screen.findByTestId("workflow-action-node-act_then")).toBeTruthy();
    expect(screen.getByTestId("workflow-action-node-act_pull")).toBeTruthy();
  });

  it("shows the active Ralph loop banner and lets the user stop the loop", async () => {
    const graphWithLoop = makeV2Graph(true);
    mockGetWorkflowGraph.mockResolvedValue(graphWithLoop);
    useWorkflowGraph.setState({
      graphBySpace: { [SPACE]: graphWithLoop },
      loadingBySpace: {},
      error: null,
    });

    render(<WorkflowsCanvas />);
    const banner = await screen.findByTestId("active-ralph-loop-banner");
    expect(banner.textContent).toContain("2 task(s)");
    expect(banner.textContent).toContain("$0.42");

    fireEvent.click(screen.getByRole("button", { name: /Stop loop/i }));
    expect(mockCloseWorkflowLoop).toHaveBeenCalledWith(SPACE, "stopped_by_user");
  });
});
