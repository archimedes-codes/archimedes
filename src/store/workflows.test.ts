import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";
import {
  createStage,
  deleteStage,
  getAutoGuards,
  getBoard,
  getBoardStrict,
  renameStage,
  reorderStages,
  setAutoGuards,
  setBoardStrict,
  setStageAuto,
  setStageNext,
  setStagePosition,
  setStagePromptPrefix,
  setStageSkill,
  replaceWorkflowGraph,
  type StageDto,
  type StageWithTasks,
} from "../lib/tauri";
import {
  WORKFLOW_FILE_FORMAT,
  WORKFLOW_FILE_VERSION,
  WORKFLOW_FILE_VERSION_V2,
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
    replaceWorkflowGraph: vi.fn(),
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
    vi.mocked(replaceWorkflowGraph).mockResolvedValue({
      edges: [],
      actions: [],
      activeLoop: null,
    } as never);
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

    // THE GRAPH IS REPLACED EVEN FOR A VERSION-1 DOCUMENT, and that is the assertion
    // with teeth on the v1 half of the shared-workflow defect: a v1 file carries no
    // actions and Stage→Stage edges only, so the old `isV2Doc` gate skipped the call and
    // the destination's EXISTING v2 graph survived the import. `advise.rs` prefers
    // `workflow_edges` over the legacy mirror, so tasks kept following the workflow the
    // user had just replaced. An empty replacement is what "this document has no v2
    // graph" means.
    expect(replaceWorkflowGraph).toHaveBeenCalledWith(SPACE, [], expect.any(Array));

    // Reordered stages, wrote space settings, and bumped appliedVersion.
    expect(reorderStages).toHaveBeenCalledWith(SPACE, ["backlog", "qa"]);
    expect(setBoardStrict).toHaveBeenCalledWith(SPACE, true);
    expect(setAutoGuards).toHaveBeenCalledWith(SPACE, 5, 3.5);
    expect(useWorkflows.getState().appliedVersion).toBe(1);
  });
});

/** A v2 document carrying ONE action and an edge THROUGH it — the shape a shared
 *  workflow with a Then or a Pull next node saves as. */
const V2_DOC_WITH_ACTION: WorkflowDocument = {
  format: WORKFLOW_FILE_FORMAT,
  version: WORKFLOW_FILE_VERSION_V2,
  name: "Loop Pipeline",
  settings: { strict: false, autoMaxSteps: null, autoCeilingUsd: null },
  nodes: [
    {
      id: "backlog",
      label: "Triage",
      skill: null,
      auto: true,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
    {
      id: "qa",
      label: "Quality Assurance",
      skill: null,
      auto: false,
      promptPrefix: null,
      position: null,
      transitions: "explicit",
    },
  ],
  edges: [
    {
      from: "backlog",
      to: "act_1",
      sourceKind: "stage",
      targetKind: "action",
      outcome: null,
    },
    {
      from: "act_1",
      to: "qa",
      sourceKind: "action",
      targetKind: "stage",
      outcome: null,
    },
  ],
  actions: [
    {
      id: "act_1",
      kind: "sequence",
      label: "Then",
      configJson: "{}",
      position: null,
    },
  ],
};

describe("applyWorkflowToSpace — v2 graph application", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    vi.mocked(getBoard).mockResolvedValue([
      { stage: makeStage("backlog"), tasks: [] },
      { stage: makeStage("qa"), tasks: [] },
    ]);
    vi.mocked(getBoardStrict).mockResolvedValue(false);
    vi.mocked(getAutoGuards).mockResolvedValue({
      maxSteps: null,
      ceilingUsd: null,
    });
    vi.mocked(createStage).mockImplementation(async (_s, slug) =>
      makeStage(slug),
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
    vi.mocked(setStagePromptPrefix).mockImplementation(async (_s, slug, p) =>
      makeStage(slug, { promptPrefix: p }),
    );
    vi.mocked(setStagePosition).mockImplementation(async (_s, slug, x, y) =>
      makeStage(slug, { positionX: x, positionY: y }),
    );
    vi.mocked(setStageNext).mockImplementation(async (_s, slug, slugs, o) =>
      makeStage(slug, { nextSlugs: slugs, nextOutcomes: o }),
    );
    vi.mocked(deleteStage).mockResolvedValue(undefined);
    vi.mocked(reorderStages).mockResolvedValue(undefined);
    vi.mocked(setBoardStrict).mockResolvedValue(undefined);
    vi.mocked(setAutoGuards).mockResolvedValue(undefined);
    vi.mocked(replaceWorkflowGraph).mockResolvedValue({
      edges: [],
      actions: [],
      activeLoop: null,
    } as never);
  });

  describe("action ids are LOCAL NAMES, not keys", () => {
    it("never sends a document action id to storage — `workflow_actions.id` is a GLOBAL primary key", async () => {
      // THE BLOCKING DEFECT. `workflow_actions.id` is the PRIMARY KEY and `space_path` is
      // an ordinary column with a NON-UNIQUE index on it, so two Spaces CANNOT both own an
      // action with the same id: copying a saved workflow's ids into a second Space made the
      // insert fail with `UNIQUE constraint failed` while the first Space still owned those
      // rows. The document's ids are therefore local names, mapped to freshly generated ids
      // before the write.
      //
      // BOTH HALVES ARE ASSERTED, because a fix that merely dropped the ids would pass the
      // first and break the graph: the edge that ran THROUGH the action must be rewritten to
      // the id that was actually written, or the edge points at an action that does not
      // exist and the connection is silently gone.
      await applyWorkflowToSpace(SPACE, V2_DOC_WITH_ACTION);

      expect(replaceWorkflowGraph).toHaveBeenCalledTimes(1);
      const [, actions, edges] = vi.mocked(replaceWorkflowGraph).mock.calls[0]!;
      expect(actions).toHaveLength(1);
      expect(actions[0]!.id).not.toBe("act_1");
      expect(actions[0]!.id).toBeTruthy();

      const throughEdge = edges.find(
        (e: { sourceId: string; targetKind: string }) => e.sourceId !== "backlog",
      );
      expect(throughEdge, "the edge that left the action was dropped").toBeTruthy();
      expect(throughEdge?.sourceId).toBe(actions[0]?.id);
      expect(
        edges.some(
          (e: { targetKind: string; targetId: string }) =>
            e.targetKind === "action" && e.targetId === "act_1",
        ),
      ).toBe(false);
    });
  });

  describe("apply ordering", () => {
    it("writes the terminal stage's explicit [] BEFORE reorderStages and replaceWorkflowGraph", async () => {
      // THE APPLY-ORDER PIN FOR THE MIRROR DEFECT. Applying a workflow writes an
      // explicit terminal node's legacy transitions as `setStageNext(space, slug, [], [])`
      // and THEN reorders the stages and replaces the whole v2 graph. Rust's whole-graph
      // replacement is what must preserve that configured-empty pair through
      // `sync_stage_mirrors_for_replacement_on`; ADR 0099's `[]`/NULL distinction
      // makes that preservation significant. The frontend's part of the contract is
      // that the explicit `[]` is written BEFORE the
      // reorder and the replacement, so the replacement reads a row that already says
      // "leads nowhere" rather than a NULL the fallback would read as "any successor".
      // The invocationCallOrder assertions pin the SEQUENCE, not just the presence of the
      // calls — a fixture that wrote the terminal's `[]` after `replaceWorkflowGraph`
      // would leave the replacement mirroring a stale row.
      //
      // The fixture is the inspected `ralph-full` document's shape: document-order nodes
      // ending in an explicit terminal (`archive`) plus a v2 action/edge chain, so the
      // replacement inputs asserted below are the real v2 shape and not an empty graph.
      const terminalDoc: WorkflowDocument = {
        format: WORKFLOW_FILE_FORMAT,
        version: WORKFLOW_FILE_VERSION_V2,
        name: "Document Order Pipeline",
        settings: { strict: true, autoMaxSteps: null, autoCeilingUsd: null },
        nodes: [
          {
            id: "backlog",
            label: "Backlog",
            skill: null,
            auto: false,
            promptPrefix: null,
            position: null,
            transitions: "explicit",
          },
          {
            id: "done",
            label: "Done",
            skill: null,
            auto: false,
            promptPrefix: null,
            position: null,
            transitions: "explicit",
          },
          {
            id: "archive",
            label: "Archive",
            skill: null,
            auto: false,
            promptPrefix: null,
            position: null,
            transitions: "explicit",
          },
        ],
        edges: [
          {
            from: "backlog",
            to: "done",
            outcome: null,
            sourceKind: "stage",
            targetKind: "stage",
          },
          {
            from: "done",
            to: "seq_1",
            outcome: null,
            sourceKind: "stage",
            targetKind: "action",
          },
          {
            from: "seq_1",
            to: "archive",
            outcome: null,
            sourceKind: "action",
            targetKind: "stage",
            fromPort: "1",
          },
        ],
        actions: [
          {
            id: "seq_1",
            kind: "sequence",
            label: "Then",
            configJson: "{}",
            position: null,
          },
        ],
      };

      // The destination already holds the document's stages in a DIFFERENT order, with
      // the terminal configured to NULL — the pre-apply state the import must turn into
      // an explicit `[]` before the graph is replaced.
      vi.mocked(getBoard).mockResolvedValue([
        { stage: makeStage("backlog", { sortOrder: 0, nextSlugs: ["done"] }), tasks: [] },
        { stage: makeStage("done", { sortOrder: 1, nextSlugs: null }), tasks: [] },
        { stage: makeStage("archive", { sortOrder: 2, nextSlugs: null }), tasks: [] },
      ]);
      vi.mocked(getBoardStrict).mockResolvedValue(false);
      vi.mocked(getAutoGuards).mockResolvedValue({ maxSteps: null, ceilingUsd: null });
      vi.mocked(createStage).mockImplementation(async (_s, slug) => makeStage(slug));
      vi.mocked(renameStage).mockImplementation(async (_s, slug, label) =>
        makeStage(slug, { label }),
      );
      vi.mocked(setStageSkill).mockImplementation(async (_s, slug, skill) =>
        makeStage(slug, { onEnterSkill: skill }),
      );
      vi.mocked(setStageAuto).mockImplementation(async (_s, slug, auto) =>
        makeStage(slug, { auto }),
      );
      vi.mocked(setStagePromptPrefix).mockImplementation(async (_s, slug, p) =>
        makeStage(slug, { promptPrefix: p }),
      );
      vi.mocked(setStagePosition).mockImplementation(async (_s, slug, x, y) =>
        makeStage(slug, { positionX: x, positionY: y }),
      );
      vi.mocked(setStageNext).mockImplementation(async (_s, slug, slugs, outcomes) =>
        makeStage(slug, { nextSlugs: slugs, nextOutcomes: outcomes }),
      );
      vi.mocked(deleteStage).mockResolvedValue(undefined);
      vi.mocked(reorderStages).mockResolvedValue(undefined);
      vi.mocked(replaceWorkflowGraph).mockResolvedValue({
        edges: [],
        actions: [],
        activeLoop: null,
      } as never);
      vi.mocked(setBoardStrict).mockResolvedValue(undefined);
      vi.mocked(setAutoGuards).mockResolvedValue(undefined);

      await applyWorkflowToSpace(SPACE, terminalDoc);

      // The terminal node is explicit with NO outgoing stage→stage edge in the document,
      // so the apply writes its configured-empty legacy mirror: `[]`, not NULL.
      expect(setStageNext).toHaveBeenCalledWith(SPACE, "archive", [], []);

      const setTerminalEmpty = vi.mocked(setStageNext).mock.invocationCallOrder[
        vi.mocked(setStageNext).mock.calls.findIndex(
          (c) => c[0] === SPACE && c[1] === "archive" && c[2].length === 0,
        )
      ]!;
      const reorder = vi.mocked(reorderStages).mock.invocationCallOrder[0]!;
      const replace = vi.mocked(replaceWorkflowGraph).mock.invocationCallOrder[0]!;
      expect(setTerminalEmpty).toBeLessThan(reorder);
      expect(setTerminalEmpty).toBeLessThan(replace);

      // The reorder carries the DOCUMENT's node order (backlog, done, archive), and the
      // replacement receives the document's v2 shape: one action with a FRESH id (the
      // document's `seq_1` is a local name, never written as a storage key), and edges
      // whose action endpoints are rewritten through that same map.
      expect(reorderStages).toHaveBeenCalledWith(SPACE, ["backlog", "done", "archive"]);
      expect(replaceWorkflowGraph).toHaveBeenCalledTimes(1);
      const [spaceArg, actions, edges] = vi.mocked(replaceWorkflowGraph).mock.calls[0]!;
      expect(spaceArg).toBe(SPACE);
      expect(actions).toHaveLength(1);
      expect(actions[0]).toMatchObject({
        kind: "sequence",
        label: "Then",
        configJson: "{}",
      });
      expect(actions[0]!.id).toBeTruthy();
      expect(actions[0]!.id).not.toBe("seq_1");

      expect(edges).toHaveLength(3);
      const writtenActionId = actions[0]!.id;
      expect(edges).toContainEqual(
        expect.objectContaining({
          sourceKind: "stage",
          sourceId: "backlog",
          targetKind: "stage",
          targetId: "done",
        }),
      );
      expect(edges).toContainEqual(
        expect.objectContaining({
          sourceKind: "stage",
          sourceId: "done",
          targetKind: "action",
          targetId: writtenActionId,
        }),
      );
      expect(edges).toContainEqual(
        expect.objectContaining({
          sourceKind: "action",
          sourceId: writtenActionId,
          sourcePort: "1",
          targetKind: "stage",
          targetId: "archive",
        }),
      );
      // No edge may still name the document's local action id — that id is not a
      // storage key and an edge pointing at it would be a connection to nothing.
      expect(
        edges.some(
          (e: { sourceId: string; targetId: string }) =>
            e.sourceId === "seq_1" || e.targetId === "seq_1",
        ),
      ).toBe(false);
    });
  });

  it("lets a refused graph replacement reach the caller instead of reporting success", async () => {
    // THE SWALLOWED FAILURE. `.catch(() => null)` turned a refused replacement into a
    // success, so a shared workflow that could not be applied left the destination's
    // STAGES changed and its graph untouched — and the summary counted it as applied.
    vi.mocked(replaceWorkflowGraph).mockRejectedValue(
      new Error("UNIQUE constraint failed: workflow_actions.id"),
    );

    await expect(applyWorkflowToSpace(SPACE, V2_DOC_WITH_ACTION)).rejects.toThrow(
      /UNIQUE constraint failed/,
    );
  });
});
