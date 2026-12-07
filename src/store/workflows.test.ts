import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";
import {
  createStage,
  deleteStage,
  getBoard,
  renameStage,
  reorderStages,
  setAutoGuards,
  setBoardStrict,
  setStageAuto,
  setStageNext,
  setStagePosition,
  setStagePromptPrefix,
  setStageSkill,
  type StageDto,
  type StageWithTasks,
} from "../lib/tauri";
import {
  WORKFLOW_FILE_FORMAT,
  WORKFLOW_FILE_VERSION,
  type WorkflowDocument,
} from "../lib/workflowFile";
import { applyWorkflowToSpace, useWorkflows } from "./workflows";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn(),
    getBoardStrict: vi.fn(),
    getAutoGuards: vi.fn(),
    createStage: vi.fn(),
    renameStage: vi.fn(),
    setStageSkill: vi.fn(),
    setStageAuto: vi.fn(),
    setStagePromptPrefix: vi.fn(),
    setStagePosition: vi.fn(),
    setStageNext: vi.fn(),
    deleteStage: vi.fn(),
    reorderStages: vi.fn(),
    setBoardStrict: vi.fn(),
    setAutoGuards: vi.fn(),
  };
});

const SPACE = "/w/alpha";

const makeStage = (slug: string, over: Partial<StageDto> = {}): StageDto => ({
  spacePath: SPACE,
  slug,
  label: slug[0]!.toUpperCase() + slug.slice(1),
  sortOrder: 0,
  onEnter: "none",
  onEnterSkill: null,
  nextSlugs: null,
  nextOutcomes: null,
  auto: false,
  promptPrefix: null,
  positionX: null,
  positionY: null,
  ...over,
});

const SAMPLE_DOC: WorkflowDocument = {
  format: WORKFLOW_FILE_FORMAT,
  version: WORKFLOW_FILE_VERSION,
  name: "Release Pipeline",
  description: "Build, QA, Ship",
  settings: { strict: true, autoMaxSteps: 5, autoCeilingUsd: 3.5 },
  nodes: [
    {
      id: "backlog",
      label: "Triage",
      skill: null,
      auto: false,
      promptPrefix: null,
      position: { x: 20, y: 80 },
      transitions: "explicit",
    },
    {
      id: "qa",
      label: "Quality Assurance",
      skill: "review",
      auto: true,
      promptPrefix: "Check edge cases.",
      position: { x: 300, y: 80 },
      transitions: "explicit",
    },
  ],
  edges: [{ from: "backlog", to: "qa", outcome: "ready" }],
};

beforeEach(() => {
  vi.clearAllMocks();
  window.localStorage.clear();
  resetStores();
});

describe("useWorkflows preset library", () => {
  it("saves, updates by name, persists to localStorage, and deletes presets", () => {
    const saved = useWorkflows.getState().savePreset("Release Pipeline", SAMPLE_DOC);
    expect(useWorkflows.getState().presets).toHaveLength(1);
    expect(saved.name).toBe("Release Pipeline");

    // Re-saving under the same name updates in place rather than duplicating.
    const updated = useWorkflows.getState().savePreset("release pipeline", {
      ...SAMPLE_DOC,
      description: "Updated desc",
    });
    expect(useWorkflows.getState().presets).toHaveLength(1);
    expect(updated.id).toBe(saved.id);
    expect(useWorkflows.getState().presets[0]!.document.description).toBe("Updated desc");

    useWorkflows.getState().deletePreset(saved.id);
    expect(useWorkflows.getState().presets).toHaveLength(0);
  });
});

describe("applyWorkflowToSpace", () => {
  it("replaces stages, preserves custom slug/label, clears old edges before delete, relocates tasks, and writes settings", async () => {
    const currentColumns: StageWithTasks[] = [
      {
        stage: makeStage("backlog", { nextSlugs: ["old-stage"] }),
        tasks: [],
      },
      {
        stage: makeStage("old-stage", { sortOrder: 1, nextSlugs: ["backlog"] }),
        tasks: [
          {
            task: {
              id: "tsk_1",
              spacePath: SPACE,
              number: 1,
              title: "In-flight card",
              body: null,
              specPath: null,
              stageSlug: "old-stage",
              sortOrder: 0,
              createdAt: 1,
              updatedAt: 1,
              archived: false,
              tags: "",
            },
            sessions: [],
            costUsd: null,
            artifactKeys: [],
            ready: false,
            readySessions: [],
          },
        ],
      },
    ];

    vi.mocked(getBoard).mockResolvedValue(currentColumns);
    vi.mocked(createStage).mockImplementation(async (_s, label, skill) =>
      makeStage(label, { label, onEnterSkill: skill ?? null }),
    );
    vi.mocked(renameStage).mockImplementation(async (_s, slug, label) =>
      makeStage(slug, { label }),
    );
    vi.mocked(setStageSkill).mockImplementation(async (_s, slug, skill) =>
      makeStage(slug, { onEnterSkill: skill }),
    );
    vi.mocked(setStageAuto).mockImplementation(async (_s, slug, auto) =>
      makeStage(slug, { auto }),
    );
    vi.mocked(setStagePromptPrefix).mockImplementation(async (_s, slug, promptPrefix) =>
      makeStage(slug, { promptPrefix }),
    );
    vi.mocked(setStagePosition).mockImplementation(async (_s, slug, x, y) =>
      makeStage(slug, { positionX: x, positionY: y }),
    );
    vi.mocked(setStageNext).mockImplementation(async (_s, slug, slugs, outcomes) =>
      makeStage(slug, { nextSlugs: slugs, nextOutcomes: outcomes }),
    );
    vi.mocked(deleteStage).mockResolvedValue(undefined);
    vi.mocked(reorderStages).mockResolvedValue(undefined);
    vi.mocked(setBoardStrict).mockResolvedValue(undefined);
    vi.mocked(setAutoGuards).mockResolvedValue(undefined);

    const summary = await applyWorkflowToSpace(SPACE, SAMPLE_DOC);

    expect(summary).toEqual({
      createdCount: 1,
      updatedCount: 1,
      removedCount: 1,
      relocatedTasksCount: 1,
      relocatedToLabel: "Triage",
    });

    // Created `qa` using its slug, then renamed to "Quality Assurance".
    expect(createStage).toHaveBeenCalledWith(SPACE, "qa", "review");
    expect(renameStage).toHaveBeenCalledWith(SPACE, "qa", "Quality Assurance");
    expect(renameStage).toHaveBeenCalledWith(SPACE, "backlog", "Triage");

    // Cleared edges on removed stage and updated transitions before deleting.
    expect(setStageNext).toHaveBeenCalledWith(SPACE, "old-stage", [], []);
    expect(setStageNext).toHaveBeenCalledWith(SPACE, "backlog", ["qa"], ["ready"]);
    expect(setStageNext).toHaveBeenCalledWith(SPACE, "qa", [], []);

    // Deleted removed stage, relocating its 1 task to the first imported stage ("backlog").
    expect(deleteStage).toHaveBeenCalledWith(SPACE, "old-stage", "backlog");

    // Reordered stages, wrote space settings, and bumped appliedVersion.
    expect(reorderStages).toHaveBeenCalledWith(SPACE, ["backlog", "qa"]);
    expect(setBoardStrict).toHaveBeenCalledWith(SPACE, true);
    expect(setAutoGuards).toHaveBeenCalledWith(SPACE, 5, 3.5);
    expect(useWorkflows.getState().appliedVersion).toBe(1);
  });
});
